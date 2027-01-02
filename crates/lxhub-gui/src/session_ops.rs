//! Mutating operations on a live [`Session`], kept in their own file to keep
//! each module focused. All methods block and run on the worker thread only.

use lxhub_core::{
    ButtonAction, ButtonAssignment, KeyboardBinding, LightingEffect, MouseAction, PollingRate,
    Profile, RgbColor,
};
use lxhub_hidpp::crc16::verify_crc16;
use lxhub_hidpp::features::hi_res_wheel::HiResWheelMode;
use lxhub_hidpp::features::onboard::{
    CurrentProfile, OnboardOperatingMode, OnboardProfiles, PROFILE_DIRECTORY_SECTOR,
    ProfileDirectoryEntry, parse_profile_directory,
};
use lxhub_hidpp::features::reprog_controls::{
    CID_BACK, CID_BACK_GENERIC, CID_BACK_MULTIPLATFORM, CID_BACK_MULTIPLATFORM_ALT, CID_FORWARD,
    CID_FORWARD_MULTIPLATFORM, CID_LEFT, CID_MIDDLE, CID_MUTE, CID_NEXT_TRACK, CID_PLAY_PAUSE,
    CID_PREVIOUS_TRACK, CID_RIGHT, CID_TILT_LEFT, CID_TILT_RIGHT, CID_VOLUME_DOWN, CID_VOLUME_UP,
    ReportingChange, ControlNumber,
};
use lxhub_hidpp::features::smart_shift::{SmartShiftMode, SmartShiftState};
use lxhub_hidpp::led::encode_effect;
use lxhub_hidpp::profiles::manage;
use lxhub_hidpp::{HidppDevice, HidrawTransport};

use crate::actions::token_to_action;
use crate::lighting_store;
use crate::macro_bindings::{MacroBindingEntry, MacroBindingStore};
use crate::messages::PerKeyColorState;
use crate::session::{PerKeyMode, Session};
use crate::session_keyboard::backlight_state_snapshot;
use crate::session_lighting::FRAME_GAP;
use crate::session_probe::profile_name;

/// Live DPI state captured before a profile or binding write.
///
/// `sensor_dpi` is the value read from `0x2201`/`0x2202`; `active_stage` is
/// the 0-based slot index reported by `0x8100` function 11. Both are optional
/// because firmware may reject a query in host mode or while waking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct RuntimeDpi {
    pub sensor_dpi: Option<u16>,
    pub active_stage: Option<u8>,
}

impl Session {
    /// Returns the HID++ handle, or a user-facing error for devices that expose
    /// no HID++ interface (mixer-only audio devices, GLightsync keyboards).
    pub(crate) fn hidpp(&mut self) -> Result<&mut HidppDevice<HidrawTransport>, String> {
        let category = self.snapshot.capabilities.category;
        self.device.as_mut().ok_or_else(|| {
            if category.is_keyboard() {
                "this keyboard exposes no HID++ interface".to_string()
            } else {
                "this device is controlled through the system audio mixer".to_string()
            }
        })
    }

    /// Refuses onboard-memory writes while the device runs a read-only factory
    /// (ROM) profile, so user flash and factory memory are never overwritten.
    pub(crate) fn ensure_writable(&self, action: &str) -> Result<(), String> {
        if self.active_read_only {
            return Err(format!(
                "the mouse is using its read-only factory profile; {action} was not written"
            ));
        }
        Ok(())
    }

    /// Returns the nearest DPI value the sensor reported, or aligns to the
    /// descriptor range when the device exposes no DPI list.
    fn round_to_supported_dpi(&self, requested: u16) -> u16 {
        if !self.supported_dpi.is_empty() {
            return self
                .supported_dpi
                .iter()
                .copied()
                .min_by_key(|value| (value.abs_diff(requested), *value))
                .unwrap_or(requested);
        }
        let range = self.snapshot.capabilities.dpi;
        let clamped = requested.clamp(range.min, range.max);
        if range.step == 0 {
            return clamped;
        }
        let offset = clamped.saturating_sub(range.min);
        let aligned = range.min + ((offset + range.step / 2) / range.step) * range.step;
        aligned.clamp(range.min, range.max)
    }

    fn read_sensor_dpi(&mut self) -> Option<u16> {
        self.hidpp()
            .ok()
            .and_then(|device| device.sensor_dpi(0).ok())
            .map(|state| state.current)
    }

    fn write_sensor_dpi(&mut self, dpi: u16) -> Result<(), String> {
        let count = self
            .hidpp()?
            .dpi_sensor_count()
            .map_err(|err| format!("failed to query the DPI sensor count: {err}"))?;
        if count == 0 {
            return Err("this device reports no adjustable DPI sensor".into());
        }
        self.hidpp()?
            .set_dpi(0, dpi)
            .map_err(|err| format!("setting {dpi} DPI failed: {err}"))
    }

    /// Writes DPI to sensor 0 and confirms it with a read-back. A single
    /// re-write is retried when the firmware acknowledged but kept the old
    /// value (for example while waking from a low-power state). A missing
    /// read-back leaves the acknowledged write standing.
    pub(crate) fn set_sensor_dpi_verified(&mut self, dpi: u16) -> Result<u16, String> {
        self.write_sensor_dpi(dpi)?;
        let Some(actual) = self.read_sensor_dpi() else {
            return Ok(dpi);
        };
        if actual == dpi {
            return Ok(dpi);
        }
        self.write_sensor_dpi(dpi)?;
        match self.read_sensor_dpi() {
            Some(retried) if retried == dpi => Ok(dpi),
            Some(retried) => Err(format!(
                "the mouse did not apply {dpi} DPI (it still reports {retried} DPI)"
            )),
            None => Ok(dpi),
        }
    }

    /// Reads the live sensor DPI and the hardware active DPI-stage index.
    ///
    /// `0x8100` function 11 returns a 0-based index into the active profile's
    /// five DPI slots (`0..=4`). On some firmware it only answers in onboard
    /// mode; when it fails the caller falls back to the profile's default slot
    /// marker.
    pub(crate) fn capture_runtime_dpi(&mut self) -> RuntimeDpi {
        let sensor_dpi = self.read_sensor_dpi();
        let active_stage = self
            .hidpp()
            .ok()
            .and_then(|device| OnboardProfiles::get_current_dpi_index(device.client_mut()).ok());
        let runtime = RuntimeDpi {
            sensor_dpi,
            active_stage,
        };
        lxhub_hidpp::diag::debug_line(
            "dpi",
            &format!(
                "capture_runtime_dpi: sensor={:?} active_stage={:?} snapshot_dpi={} snapshot_stage={}",
                runtime.sensor_dpi,
                runtime.active_stage,
                self.snapshot.current_dpi,
                self.snapshot.active_stage
            ),
        );
        runtime
    }

    /// Resolves the active DPI stage to use for a write or restore.
    ///
    /// Priority: the live `0x8100` function 11 index (0-based), then a slot
    /// whose stored DPI equals the live sensor reading (covers firmware whose
    /// function 11 fails on wired devices), then the profile's default-slot
    /// marker, then `profile.active_dpi`, clamped to the ladder length.
    fn resolve_stage_index(&self, profile: &Profile, runtime: RuntimeDpi) -> usize {
        if profile.dpi_levels.is_empty() {
            return 0;
        }
        let last = profile.dpi_levels.len() - 1;
        runtime
            .active_stage
            .map(usize::from)
            .filter(|index| *index <= last)
            .or_else(|| {
                runtime.sensor_dpi.and_then(|dpi| {
                    profile
                        .dpi_levels
                        .iter()
                        .position(|level| level.x == dpi)
                })
            })
            .or_else(|| profile.dpi_levels.iter().position(|level| level.is_default))
            .unwrap_or_else(|| usize::from(profile.active_dpi).min(last))
    }

    /// Keeps the live sensor DPI in the active slot without changing the
    /// profile's default-slot pointer.
    ///
    /// A button-binding edit must never move `default_dpi_stage` (sector byte
    /// 1): that byte decides which slot a later profile switch loads. Only the
    /// active slot's value is refreshed when the sensor reports a different
    /// live value, so selecting that slot after the reload reproduces the
    /// sensitivity the user had before the edit. If the sensor value already
    /// matches the stored slot, the sector DPI bytes stay unchanged.
    fn preserve_live_dpi_in_profile(&self, profile: &mut Profile, runtime: RuntimeDpi) {
        if profile.dpi_levels.is_empty() {
            return;
        }
        let index = self.resolve_stage_index(profile, runtime);
        let Some(dpi) = runtime.sensor_dpi else {
            return;
        };
        let previous = profile.dpi_levels.get(index).map(|level| level.x);
        if previous.is_some_and(|value| value != dpi) {
            let default_slot = profile.dpi_levels.iter().position(|level| level.is_default);
            lxhub_hidpp::diag::debug_line(
                "dpi",
                &format!(
                    "preserve_live_dpi_in_profile: slot {index} {} -> {dpi} DPI (default slot stays {default_slot:?})",
                    previous.unwrap_or(0)
                ),
            );
            let level = &mut profile.dpi_levels[index];
            level.x = dpi;
            level.y = dpi;
        }
    }

    /// Selects the runtime DPI stage and confirms the sensor reports the slot's
    /// value.
    ///
    /// The profile reload applies the default slot first; this immediately
    /// selects the 0-based active slot with `0x8100` function 12 so a binding
    /// write cannot leave the mouse on the profile's default DPI. A temporary
    /// `0x2201`/`0x2202` write is only attempted when selecting the slot is not
    /// enough. The profile's default-slot marker and `active_dpi` are never
    /// changed here.
    pub(crate) fn sync_runtime_dpi(
        &mut self,
        profile: &Profile,
        runtime: RuntimeDpi,
    ) -> Result<(u16, usize), String> {
        let index = self.resolve_stage_index(profile, runtime);
        let Some(level) = profile.dpi_levels.get(index).copied() else {
            return Ok((self.snapshot.current_dpi, index));
        };
        let target = level.x;
        if self.snapshot.has_onboard_profiles
            && let Err(err) =
                OnboardProfiles::set_current_dpi_index(self.hidpp()?.client_mut(), index as u8)
        {
            lxhub_hidpp::diag::debug_line(
                "dpi",
                &format!("setCurrentDpiIndex({index}) failed during restore: {err}"),
            );
        }
        if !self.snapshot.has_dpi {
            self.snapshot.current_dpi = target;
            self.snapshot.active_stage = index as u8;
            self.snapshot.dpi_stages = profile.dpi_levels.clone();
            return Ok((target, index));
        }
        let read = self.read_sensor_dpi();
        let confirmed = if read == Some(target) {
            target
        } else {
            match self.set_sensor_dpi_verified(target) {
                Ok(value) => value,
                Err(err) => {
                    // In onboard mode a G502 X refuses temporary sensor
                    // writes (HID++ invalid argument); the selected profile
                    // slot should still apply, so re-read once.
                    if self.read_sensor_dpi() == Some(target) {
                        target
                    } else {
                        return Err(format!(
                            "DPI stayed at {:?} instead of {target} after selecting slot {index}: {err}",
                            read
                        ));
                    }
                }
            }
        };
        if confirmed != target {
            return Err(format!(
                "the mouse reports {confirmed} DPI after selecting slot {index} (expected {target})"
            ));
        }
        lxhub_hidpp::diag::debug_line(
            "dpi",
            &format!(
                "sync_runtime_dpi: slot={index} target={target} confirmed={confirmed} default_slot={:?}",
                profile.dpi_levels.iter().position(|level| level.is_default)
            ),
        );
        self.snapshot.current_dpi = confirmed;
        self.snapshot.active_stage = index as u8;
        self.snapshot.dpi_stages = profile.dpi_levels.clone();
        Ok((confirmed, index))
    }

    /// Restores the captured DPI state after an onboard-profile reload.
    fn restore_runtime_dpi(&mut self, profile: &Profile, runtime: RuntimeDpi) -> Result<(), String> {
        if !self.snapshot.has_dpi || profile.dpi_levels.is_empty() {
            return Ok(());
        }
        self.sync_runtime_dpi(profile, runtime).map(|_| ())
    }

    /// Makes the firmware re-read the active profile sector and select `slot`.
    ///
    /// Writing flash alone does not apply changes on a mouse that was left in
    /// host mode, and selecting the already-active profile is a no-op on some
    /// firmwares. The reload therefore ensures onboard mode, hops to another
    /// enabled user slot and straight back when one exists, otherwise bounces
    /// `Host → Onboard`, then selects `slot`. The bounce reloads the profile's
    /// default DPI slot, so callers re-select the runtime slot afterwards.
    pub(crate) fn reload_onboard_profile_at(&mut self, slot: u8) -> Result<(), String> {
        if !self.snapshot.has_onboard_profiles {
            return Ok(());
        }
        let number = slot.saturating_add(1);
        let other_slot = self
            .directory
            .iter()
            .enumerate()
            .find(|(index, entry)| {
                *index != usize::from(slot)
                    && entry.enabled
                    && entry.sector_id != 0
                    && entry.sector_id != lxhub_hidpp::features::onboard::PROFILE_DIRECTORY_END
            })
            .map(|(index, _)| index as u8);
        let device = self.hidpp()?;
        let client = device.client_mut();
        let mode = OnboardProfiles::get_mode(client).ok();
        lxhub_hidpp::diag::debug_line(
            "onboard",
            &format!(
                "reload profile slot={slot} number={number} mode={mode:?} other_slot={other_slot:?}"
            ),
        );
        if !matches!(mode, Some(OnboardOperatingMode::Onboard)) {
            OnboardProfiles::set_mode(client, OnboardOperatingMode::Onboard).map_err(|err| {
                format!("failed to select onboard mode (HID++ 0x8100 setMode): {err}")
            })?;
            OnboardProfiles::set_current_profile(client, CurrentProfile { bank: 0, number })
                .map_err(|err| {
                    format!(
                        "failed to activate onboard profile {number} (HID++ 0x8100 setCurrentProfile): {err}"
                    )
                })?;
        } else if let Some(other) = other_slot {
            let other_number = other.saturating_add(1);
            OnboardProfiles::set_current_profile(
                client,
                CurrentProfile {
                    bank: 0,
                    number: other_number,
                },
            )
            .map_err(|err| {
                format!(
                    "failed to hop to onboard profile {other_number} while reloading (HID++ 0x8100 setCurrentProfile): {err}"
                )
            })?;
            OnboardProfiles::set_current_profile(client, CurrentProfile { bank: 0, number })
                .map_err(|err| {
                    format!(
                        "failed to activate onboard profile {number} (HID++ 0x8100 setCurrentProfile): {err}"
                    )
                })?;
        } else {
            OnboardProfiles::set_mode(client, OnboardOperatingMode::Host).map_err(|err| {
                format!("failed to leave onboard mode for a profile reload (HID++ 0x8100 setMode): {err}")
            })?;
            OnboardProfiles::set_mode(client, OnboardOperatingMode::Onboard).map_err(|err| {
                format!("failed to select onboard mode (HID++ 0x8100 setMode): {err}")
            })?;
            OnboardProfiles::set_current_profile(client, CurrentProfile { bank: 0, number })
                .map_err(|err| {
                    format!(
                        "failed to activate onboard profile {number} (HID++ 0x8100 setCurrentProfile): {err}"
                    )
                })?;
        }
        Ok(())
    }

    fn read_valid_sector_raw(&mut self, sector: u16) -> Option<Vec<u8>> {
        let size = self.sector_size;
        let device = self.hidpp().ok()?;
        let raw = OnboardProfiles::read_sector(device.client_mut(), sector, size).ok()?;
        verify_crc16(&raw).is_ok().then_some(raw)
    }

    fn restore_valid_sector(
        &mut self,
        sector: u16,
        previous: Option<&[u8]>,
    ) -> Option<Result<(), String>> {
        let raw = previous?;
        let result = (|| -> Result<(), String> {
            let device = self.hidpp()?;
            OnboardProfiles::write_sector(device.client_mut(), sector, raw)
                .map_err(|err| err.to_string())
        })();
        Some(result)
    }

    fn restore_note(result: Option<Result<(), String>>) -> String {
        match result {
            Some(Ok(())) => " (previous sector restored)".into(),
            Some(Err(err)) => format!(" (restoring previous sector failed: {err})"),
            None => String::new(),
        }
    }

    /// Writes one profile sector and verifies the full read-back: CRC, buttons,
    /// DPI stages, name, polling rate and lighting. On any mismatch the previous
    /// valid sector is written back and the error names the exact field,
    /// format, sector, slot and HID++ error.
    pub(crate) fn write_profile_verified(
        &mut self,
        sector: u16,
        profile: &Profile,
        slot: u8,
        action: &str,
    ) -> Result<(), String> {
        if sector == PROFILE_DIRECTORY_SECTOR {
            return Err(format!(
                "refusing to write a profile into the directory sector 0x0000 ({action})"
            ));
        }
        let format = self.profile_format;
        let size = self.sector_size;
        if !lxhub_hidpp::profiles::supports_write(format) {
            return Err(format!(
                "this mouse uses read-only onboard profile format {format}; {action} was not written"
            ));
        }
        let context = format!(
            "{action}, format {format}, sector 0x{sector:04x}, profile slot {}",
            slot.saturating_add(1)
        );
        let encoded = lxhub_hidpp::profiles::encode_profile(format, profile, size).map_err(|err| {
            format!("failed to encode onboard profile ({context}): {err}")
        })?;
        let previous = self.read_valid_sector_raw(sector);
        let write = {
            let device = self.hidpp()?;
            OnboardProfiles::write_sector(device.client_mut(), sector, &encoded)
        };
        if let Err(err) = write {
            let restore = self.restore_valid_sector(sector, previous.as_deref());
            return Err(format!(
                "failed to write onboard profile ({context}): {err}{}",
                Self::restore_note(restore)
            ));
        }
        let readback = {
            let device = self.hidpp()?;
            OnboardProfiles::read_sector(device.client_mut(), sector, size)
        };
        let raw = match readback {
            Ok(raw) => raw,
            Err(err) => {
                let restore = self.restore_valid_sector(sector, previous.as_deref());
                return Err(format!(
                    "onboard profile readback failed ({context}): {err}{}",
                    Self::restore_note(restore)
                ));
            }
        };
        let stored = match lxhub_hidpp::profiles::decode_profile(format, &raw) {
            Ok(profile) => profile,
            Err(err) => {
                let restore = self.restore_valid_sector(sector, previous.as_deref());
                let field = if matches!(err, lxhub_hidpp::HidppError::Crc { .. }) {
                    "field profile CRC"
                } else if err.to_string().contains("polling interval") {
                    "field polling rate"
                } else {
                    "field profile decode"
                };
                return Err(format!(
                    "onboard profile readback decode failed ({context}): {field}: {err}{}",
                    Self::restore_note(restore)
                ));
            }
        };
        let mismatches = Self::profile_mismatches(profile, &stored, &raw);
        if !mismatches.is_empty() {
            let restore = self.restore_valid_sector(sector, previous.as_deref());
            let message = format!(
                "the mouse did not store the requested profile fields ({context}): {}{}",
                mismatches.join("; "),
                Self::restore_note(restore)
            );
            eprintln!("LX-Hub-Next: {message}");
            return Err(message);
        }
        Ok(())
    }

    fn directory_mismatches(
        expected: &[ProfileDirectoryEntry],
        raw: &[u8],
        profile_count: u8,
        sector_size: u16,
    ) -> Vec<String> {
        let mut mismatches = Vec::new();
        if raw.len() != usize::from(sector_size) {
            mismatches.push(format!(
                "field directory sector size expected {sector_size}, mouse stored {}",
                raw.len()
            ));
        }
        if let Err(err) = verify_crc16(raw) {
            mismatches.push(format!("field directory CRC: {err}"));
            return mismatches;
        }
        let stored = parse_profile_directory(raw);
        let terminator = stored.len() * 4;
        let terminator_bytes = raw.get(terminator..terminator + 4);
        if terminator_bytes != Some(&[0xFF, 0xFF, 0x00, 0x00]) {
            mismatches.push(format!(
                "field directory terminator expected ff ff 00 00 at offset {terminator}, mouse stored {}",
                terminator_bytes
                    .map(Self::hex_bytes)
                    .unwrap_or_else(|| "end of sector".into())
            ));
        }
        if stored != expected {
            mismatches.push(format!(
                "field directory entry count expected {}, mouse stored {}",
                expected.len(),
                stored.len()
            ));
            let count = expected.len().max(stored.len());
            for index in 0..count {
                match (expected.get(index), stored.get(index)) {
                    (Some(want), Some(got)) if want == got => {}
                    (Some(want), Some(got)) => mismatches.push(format!(
                        "field directory entry {index} expected sector 0x{:04x} enabled {}, mouse stored sector 0x{:04x} enabled {}",
                        want.sector_id, want.enabled, got.sector_id, got.enabled
                    )),
                    (Some(want), None) => mismatches.push(format!(
                        "field directory entry {index} expected sector 0x{:04x} enabled {}, mouse stored <missing>",
                        want.sector_id, want.enabled
                    )),
                    (None, Some(got)) => mismatches.push(format!(
                        "field directory entry {index} expected <missing>, mouse stored sector 0x{:04x} enabled {}",
                        got.sector_id, got.enabled
                    )),
                    (None, None) => {}
                }
            }
        }
        if let Err(err) = manage::validate_directory(&stored, profile_count) {
            mismatches.push(format!("field directory entries invalid: {err}"));
        }
        mismatches
    }

    /// Writes the sealed profile directory and verifies the read-back: CRC-16,
    /// `ffff 0000` terminator, entries and allowed sectors. A mismatch restores
    /// the previous valid directory when one existed.
    pub(crate) fn write_directory_verified(
        &mut self,
        entries: &[ProfileDirectoryEntry],
        action: &str,
    ) -> Result<(), String> {
        let format = self.profile_format;
        let size = self.sector_size;
        manage::validate_directory(entries, self.profile_count).map_err(|err| {
            format!(
                "refusing to write invalid profile directory ({action}, format {format}, sector 0x0000): {err}"
            )
        })?;
        let previous = self.read_valid_sector_raw(PROFILE_DIRECTORY_SECTOR);
        let write = {
            let device = self.hidpp()?;
            manage::write_directory(device.client_mut(), entries, size)
        };
        if let Err(err) = write {
            let restore = self.restore_valid_sector(PROFILE_DIRECTORY_SECTOR, previous.as_deref());
            return Err(format!(
                "failed to write profile directory ({action}, format {format}, sector 0x0000): {err}{}",
                Self::restore_note(restore)
            ));
        }
        let readback = {
            let device = self.hidpp()?;
            OnboardProfiles::read_sector(device.client_mut(), PROFILE_DIRECTORY_SECTOR, size)
        };
        let raw = match readback {
            Ok(raw) => raw,
            Err(err) => {
                let restore =
                    self.restore_valid_sector(PROFILE_DIRECTORY_SECTOR, previous.as_deref());
                return Err(format!(
                    "profile directory readback failed ({action}, format {format}, sector 0x0000): {err}{}",
                    Self::restore_note(restore)
                ));
            }
        };
        let mismatches =
            Self::directory_mismatches(entries, &raw, self.profile_count, size);
        if !mismatches.is_empty() {
            let restore = self.restore_valid_sector(PROFILE_DIRECTORY_SECTOR, previous.as_deref());
            let message = format!(
                "the mouse did not store the requested profile directory ({action}, format {format}, sector 0x0000): {}{}",
                mismatches.join("; "),
                Self::restore_note(restore)
            );
            eprintln!("LX-Hub-Next: {message}");
            return Err(message);
        }
        Ok(())
    }

    fn restore_transaction_backups(
        &mut self,
        backups: &[(u16, Option<Vec<u8>>)],
    ) -> Vec<String> {
        let mut failures = Vec::new();
        let mut restored_any = false;
        for (sector, previous) in backups.iter().rev() {
            if let Some(raw) = previous {
                let result = (|| -> Result<(), String> {
                    let device = self.hidpp()?;
                    OnboardProfiles::write_sector(device.client_mut(), *sector, raw)
                        .map_err(|err| err.to_string())
                })();
                match result {
                    Ok(()) => restored_any = true,
                    Err(err) => failures.push(format!("sector 0x{sector:04x}: {err}")),
                }
            }
        }
        if !failures.is_empty() {
            vec![format!(
                "restoring previous sectors failed ({})",
                failures.join("; ")
            )]
        } else if restored_any {
            vec!["previous sectors restored".into()]
        } else {
            Vec::new()
        }
    }

    /// Transactional profile + directory write: every profile sector is written
    /// and verified first, then the sealed directory is written and verified.
    /// Any failure restores the previously valid profile sectors and directory.
    pub(crate) fn write_profiles_and_directory_verified(
        &mut self,
        writes: &[(u16, Profile)],
        entries: &[ProfileDirectoryEntry],
        action: &str,
    ) -> Result<(), String> {
        let format = self.profile_format;
        let size = self.sector_size;
        manage::validate_directory(entries, self.profile_count).map_err(|err| {
            format!(
                "refusing to write invalid profile directory ({action}, format {format}, sector 0x0000): {err}"
            )
        })?;
        for (sector, profile) in writes {
            lxhub_hidpp::profiles::encode_profile(format, profile, size).map_err(|err| {
                format!(
                    "failed to encode onboard profile ({action}, format {format}, sector 0x{sector:04x}): {err}"
                )
            })?;
        }
        let backups: Vec<(u16, Option<Vec<u8>>)> = writes
            .iter()
            .map(|(sector, _)| (*sector, self.read_valid_sector_raw(*sector)))
            .collect();
        for (sector, profile) in writes {
            let slot = entries
                .iter()
                .position(|entry| entry.sector_id == *sector)
                .map(|index| index as u8)
                .unwrap_or(profile.index);
            if let Err(err) = self.write_profile_verified(*sector, profile, slot, action) {
                let notes = self.restore_transaction_backups(&backups);
                return Err(if notes.is_empty() {
                    err
                } else {
                    format!("{err} ({})", notes.join("; "))
                });
            }
        }
        if let Err(err) = self.write_directory_verified(entries, action) {
            let notes = self.restore_transaction_backups(&backups);
            return Err(if notes.is_empty() {
                err
            } else {
                format!("{err} ({})", notes.join("; "))
            });
        }
        Ok(())
    }

    fn install_migrated_state(
        &mut self,
        entries: Vec<ProfileDirectoryEntry>,
        slot: usize,
        sector: u16,
        profile: Profile,
        runtime: RuntimeDpi,
    ) -> Result<(), String> {
        self.sectors = entries.iter().map(|entry| entry.sector_id).collect();
        self.directory = entries;
        self.active_sector = Some(sector);
        self.active_profile = Some(profile.clone());
        self.active_read_only = false;
        self.user_directory_present = true;
        self.reload_onboard_profile_at(slot as u8)?;
        self.snapshot.active_profile_slot = slot as u8;
        self.snapshot.active_profile_name = profile_name(&profile, slot as u8);
        self.snapshot.buttons = profile.buttons.clone();
        self.snapshot.gshift_buttons = profile.gshift_buttons.clone();
        self.snapshot.dpi_stages = profile.dpi_levels.clone();
        self.snapshot.active_stage = profile.active_dpi;
        self.restore_runtime_dpi(&profile, runtime)?;
        Ok(())
    }

    fn migrate_into_existing_directory(
        &mut self,
        mut source: Profile,
        preferred_slot: usize,
        format: u8,
        size: u16,
        runtime: RuntimeDpi,
    ) -> Result<(), String> {
        let mut entries = self.directory.clone();
        let capacity = usize::from(self.profile_count.max(1));
        if manage::validate_directory(&entries, self.profile_count).is_err()
            || entries.is_empty()
        {
            return Err(
                "the device reported an invalid user profile directory; refusing to overwrite it"
                    .into(),
            );
        }
        let mut target_slot = entries.iter().position(|entry| !entry.enabled);
        if let Some(index) = target_slot {
            entries[index].enabled = true;
        }
        if target_slot.is_none() {
            let mut unreadable = None;
            for (index, entry) in entries.iter().enumerate() {
                if !entry.enabled {
                    continue;
                }
                let readable = self
                    .hidpp()
                    .ok()
                    .and_then(|device| {
                        device
                            .read_profile(format, entry.sector_id, size)
                            .ok()
                    })
                    .is_some();
                if !readable {
                    unreadable = Some(index);
                    break;
                }
            }
            if let Some(index) = unreadable {
                entries[index].enabled = true;
                target_slot = Some(index);
            }
        }
        if target_slot.is_none() && entries.len() < capacity {
            let sector = manage::next_free_sector(&entries, self.profile_count).ok_or_else(|| {
                "no free onboard sector for migrated profile".to_string()
            })?;
            entries.push(ProfileDirectoryEntry {
                sector_id: sector,
                enabled: true,
            });
            target_slot = Some(entries.len() - 1);
        }
        let target_slot = target_slot.unwrap_or_else(|| {
            preferred_slot.min(entries.len().saturating_sub(1))
        });
        entries[target_slot].enabled = true;
        let sector = entries[target_slot].sector_id;
        source.index = target_slot as u8;
        if source.name.trim().is_empty() {
            source.name = format!("Profile {}", target_slot + 1);
        }
        self.preserve_live_dpi_in_profile(&mut source, runtime);
        self.write_profiles_and_directory_verified(
            &[(sector, source.clone())],
            &entries,
            "profile migration",
        )?;
        self.install_migrated_state(entries, target_slot, sector, source, runtime)
    }

    fn migrate_fresh_directory(
        &mut self,
        base_profile: Profile,
        active_slot: usize,
        runtime: RuntimeDpi,
    ) -> Result<(), String> {
        let format = self.profile_format;
        let size = self.sector_size;
        let capacity = usize::from(self.profile_count.max(1));
        let range = self.snapshot.capabilities.dpi;
        let factory_dir = self.factory_directory.clone();
        let factory_len = factory_dir.len().min(capacity);
        let target_len = if factory_len > 0 {
            factory_len
        } else {
            capacity
        }
        .max(active_slot + 1)
        .min(capacity);
        let mut entries = Vec::with_capacity(target_len);
        for slot in 0..target_len {
            let enabled = factory_dir
                .get(slot)
                .map(|entry| entry.enabled)
                .unwrap_or(true)
                || slot == active_slot;
            entries.push(ProfileDirectoryEntry {
                sector_id: (slot as u16) + 1,
                enabled,
            });
        }
        let mut writes: Vec<(u16, Profile)> = Vec::new();
        for (slot, entry) in entries.iter().enumerate() {
            if !entry.enabled {
                continue;
            }
            let mut profile = if slot == active_slot {
                base_profile.clone()
            } else if let Some(factory_entry) = factory_dir.get(slot).filter(|entry| entry.enabled)
            {
                self.hidpp()
                    .ok()
                    .and_then(|device| {
                        device
                            .read_profile_checked(format, factory_entry.sector_id, size, false)
                            .ok()
                    })
                    .unwrap_or_else(|| manage::default_profile(slot as u8, range))
            } else {
                manage::default_profile(slot as u8, range)
            };
            profile.index = slot as u8;
            if profile.name.trim().is_empty() {
                profile.name = format!("Profile {}", slot + 1);
            }
            if slot == active_slot {
                self.preserve_live_dpi_in_profile(&mut profile, runtime);
            }
            writes.push((entry.sector_id, profile));
        }
        self.write_profiles_and_directory_verified(&writes, &entries, "profile migration")?;
        let sector = entries[active_slot].sector_id;
        let profile = writes
            .iter()
            .find(|(entry_sector, _)| *entry_sector == sector)
            .map(|(_, profile)| profile.clone())
            .ok_or_else(|| "migrated active profile was not written".to_string())?;
        self.install_migrated_state(entries, active_slot, sector, profile, runtime)
    }

    /// Seeds a writable user profile catalog from the loaded factory profile(s)
    /// and writes a sealed directory, so the first edit on a fresh mouse (or a
    /// mouse running a read-only ROM profile) succeeds without discarding the
    /// existing user profiles.
    fn migrate_profile_to_writable(&mut self, runtime: RuntimeDpi) -> Result<(), String> {
        if !self.snapshot.has_onboard_profiles {
            return Err("this device exposes no onboard profile memory".into());
        }
        let format = self.profile_format;
        let size = self.sector_size;
        if !lxhub_hidpp::profiles::supports_write(format) {
            return Err(format!(
                "this mouse uses read-only onboard profile format {format}; profile edits were not written"
            ));
        }
        let capacity = usize::from(self.profile_count.max(1));
        let active_slot = usize::from(self.snapshot.active_profile_slot).min(capacity - 1);
        let range = self.snapshot.capabilities.dpi;
        let source = self
            .active_profile
            .clone()
            .unwrap_or_else(|| manage::default_profile(active_slot as u8, range));
        if self.user_directory_present && !self.directory.is_empty() {
            self.migrate_into_existing_directory(source, active_slot, format, size, runtime)
        } else {
            self.migrate_fresh_directory(source, active_slot, runtime)
        }
    }

    /// Ensures the session has a writable onboard profile, migrating from a
    /// read-only factory profile when needed.
    pub(crate) fn prepare_writable_profile(
        &mut self,
        action: &str,
        runtime: RuntimeDpi,
    ) -> Result<(), String> {
        if !self.snapshot.has_onboard_profiles {
            return Err(format!(
                "this device exposes no onboard profile memory; {action} was not written"
            ));
        }
        if !lxhub_hidpp::profiles::supports_write(self.profile_format) {
            return Err(format!(
                "this mouse uses read-only onboard profile format {}; {action} was not written",
                self.profile_format
            ));
        }
        if self.active_read_only || self.active_sector.is_none() || self.active_profile.is_none() {
            self.migrate_profile_to_writable(runtime)?;
        }
        self.ensure_writable(action)
    }

    /// Compares the requested button tables with the profile the mouse stored.
    ///
    /// Software macros are encoded in onboard memory as reserved keyboard
    /// marker keys, so the requested profile is normalised the same way before
    /// comparing it with the decoded readback. Each mismatch reports the exact
    /// requested and stored four-byte binding from the sector.
    fn binding_mismatches(requested: &Profile, stored: &Profile, raw_sector: &[u8]) -> Vec<String> {
        let mut mismatches = Vec::new();
        for (layer, layer_label, requested_list, stored_list, base) in [
            (0u8, "Primary", &requested.buttons, &stored.buttons, 32usize),
            (
                1u8,
                "G-Shift",
                &requested.gshift_buttons,
                &stored.gshift_buttons,
                96usize,
            ),
        ] {
            for button in 1..=16u8 {
                let requested_action = requested_list
                    .iter()
                    .find(|assignment| assignment.button == button)
                    .map(|assignment| &assignment.action);
                let expected = match requested_action {
                    None | Some(ButtonAction::Disabled) => None,
                    Some(ButtonAction::Macro(_)) => {
                        lxhub_core::macro_marker_binding(button, layer).map(ButtonAction::Keyboard)
                    }
                    Some(other) => Some(other.clone()),
                };
                let actual = stored_list
                    .iter()
                    .find(|assignment| assignment.button == button)
                    .map(|assignment| assignment.action.clone())
                    .filter(|action| *action != ButtonAction::Disabled);
                if expected == actual {
                    continue;
                }
                let expected_bytes = match requested_action {
                    Some(action) if *action != ButtonAction::Disabled => {
                        lxhub_hidpp::profiles::buttons::action_to_bytes_at(action, button, layer)
                    }
                    _ => [0xFF; 4],
                };
                let offset = base + usize::from(button - 1) * 4;
                let stored_bytes: [u8; 4] = raw_sector
                    .get(offset..offset + 4)
                    .and_then(|slice| slice.try_into().ok())
                    .unwrap_or([0xFF; 4]);
                let expected_label = match requested_action {
                    Some(ButtonAction::Macro(id)) => match &expected {
                        Some(ButtonAction::Keyboard(binding)) => format!(
                            "Macro {id} (trigger marker {})",
                            crate::actions::action_label(&ButtonAction::Keyboard(*binding))
                        ),
                        _ => format!("Macro {id}"),
                    },
                    Some(action) => crate::actions::action_label(action),
                    None => "Disabled".into(),
                };
                let stored_label = actual
                    .as_ref()
                    .map(crate::actions::action_label)
                    .unwrap_or_else(|| "Disabled/unreadable".into());
                mismatches.push(format!(
                    "button {button} ({layer_label}) expected {expected_label} bytes {:02X} {:02X} {:02X} {:02X}, mouse stored {stored_label} bytes {:02X} {:02X} {:02X} {:02X}",
                    expected_bytes[0],
                    expected_bytes[1],
                    expected_bytes[2],
                    expected_bytes[3],
                    stored_bytes[0],
                    stored_bytes[1],
                    stored_bytes[2],
                    stored_bytes[3],
                ));
            }
        }
        mismatches
    }

    fn hex_bytes(bytes: &[u8]) -> String {
        bytes
            .iter()
            .map(|byte| format!("{byte:02X}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Onboard profile storage is 24 UTF-16 code units long; truncate the
    /// expected name the same way the encoder does before comparing.
    fn canonical_profile_name(name: &str) -> String {
        let units: Vec<u16> = name.encode_utf16().take(24).collect();
        String::from_utf16_lossy(&units)
    }

    fn canonical_active_stage(profile: &Profile) -> usize {
        let last = profile.dpi_levels.len().saturating_sub(1);
        profile
            .dpi_levels
            .iter()
            .position(|level| level.is_default)
            .unwrap_or_else(|| usize::from(profile.active_dpi).min(last))
    }

    /// Compares every readable profile field stored in onboard memory with the
    /// requested profile. Each mismatch names the exact field and both values.
    fn profile_mismatches(requested: &Profile, stored: &Profile, raw_sector: &[u8]) -> Vec<String> {
        let mut mismatches = Vec::new();
        let buttons = Self::binding_mismatches(requested, stored, raw_sector);
        if !buttons.is_empty() {
            mismatches.push(format!("field buttons: {}", buttons.join("; ")));
        }

        let expected_name = Self::canonical_profile_name(&requested.name);
        if stored.name != expected_name {
            mismatches.push(format!(
                "field name expected {:?}, mouse stored {:?}",
                expected_name, stored.name
            ));
        }

        let expected_levels: Vec<u16> = requested.dpi_levels.iter().map(|level| level.x).collect();
        let stored_levels: Vec<u16> = stored.dpi_levels.iter().map(|level| level.x).collect();
        if expected_levels != stored_levels {
            mismatches.push(format!(
                "field dpi stages expected {:?}, mouse stored {:?}",
                expected_levels, stored_levels
            ));
        }
        if !requested.dpi_levels.is_empty() {
            let expected_stage = Self::canonical_active_stage(requested);
            let stored_stage = usize::from(stored.active_dpi);
            if expected_stage != stored_stage {
                mismatches.push(format!(
                    "field active dpi stage expected {expected_stage}, mouse stored {stored_stage}"
                ));
            }
        }

        if requested.polling_rate != stored.polling_rate {
            mismatches.push(format!(
                "field polling rate expected {} Hz, mouse stored {} Hz",
                requested.polling_rate.as_hz(),
                stored.polling_rate.as_hz()
            ));
        }

        let expected_lighting = encode_effect(&requested.lighting.effect);
        let stored_lighting = raw_sector
            .get(208..219)
            .and_then(|slice| <[u8; 11]>::try_from(slice).ok())
            .unwrap_or_else(|| encode_effect(&stored.lighting.effect));
        if expected_lighting != stored_lighting {
            mismatches.push(format!(
                "field lighting expected [{}], mouse stored [{}]",
                Self::hex_bytes(&expected_lighting),
                Self::hex_bytes(&stored_lighting)
            ));
        }
        mismatches
    }

    /// Writes the active profile, verifies the complete stored profile by
    /// read-back, and reloads the onboard profile so the hardware applies it.
    pub(crate) fn write_active_profile_and_reload(
        &mut self,
        profile: &Profile,
    ) -> Result<(), String> {
        let sector = self
            .active_sector
            .ok_or("active profile has no onboard sector")?;
        let slot = self.snapshot.active_profile_slot;
        self.write_profile_verified(sector, profile, slot, "profile save")?;
        self.reload_onboard_profile_at(slot)?;
        Ok(())
    }

    pub fn set_dpi(&mut self, dpi: u16) -> Result<(), String> {
        self.set_dpi_confirmed(dpi).map(|_| ())
    }

    /// Sets and confirms sensor DPI, then stores the confirmed value in the
    /// active onboard profile slot so profile switches and restarts keep it.
    ///
    /// Onboard-profile mice get the value written into the active DPI slot and
    /// reloaded from flash, the same path used by vendor software. That avoids
    /// a temporary `0x2201`/`0x2202` write that G502 X firmware refuses in
    /// onboard mode (HID++ 0x05) or that the next profile load would overwrite.
    /// The default-slot byte (byte 1 of the sector) is not moved; only the slot
    /// the mouse is currently running in is edited, then re-selected after the
    /// reload. Devices without a writable profile use the sensor write path.
    pub fn set_dpi_confirmed(&mut self, dpi: u16) -> Result<u16, String> {
        if !self.snapshot.has_dpi {
            return Err("this device has no adjustable DPI control".into());
        }
        let onboard_persist = self.snapshot.has_onboard_profiles
            && lxhub_hidpp::profiles::supports_write(self.profile_format);
        let target = self.round_to_supported_dpi(dpi);
        if !onboard_persist {
            let confirmed = self.set_sensor_dpi_verified(target)?;
            self.snapshot.current_dpi = confirmed;
            return Ok(confirmed);
        }
        let runtime = self.capture_runtime_dpi();
        self.prepare_writable_profile("DPI change", runtime)?;
        let profile = self
            .active_profile
            .clone()
            .ok_or("no active profile is loaded")?;
        if profile.dpi_levels.is_empty() {
            let confirmed = self.set_sensor_dpi_verified(target)?;
            self.snapshot.current_dpi = confirmed;
            return Ok(confirmed);
        }
        let stage = self.resolve_stage_index(&profile, runtime);
        let mut updated = profile;
        let level = updated
            .dpi_levels
            .get_mut(stage)
            .ok_or("invalid DPI stage")?;
        level.x = target;
        level.y = target;
        lxhub_hidpp::diag::debug_line(
            "dpi",
            &format!(
                "set_dpi_confirmed: requested={dpi} target={target} runtime={runtime:?} slot={stage} default_slot={:?} stages={:?}",
                updated
                    .dpi_levels
                    .iter()
                    .position(|level| level.is_default),
                updated
                    .dpi_levels
                    .iter()
                    .map(|level| level.x)
                    .collect::<Vec<_>>()
            ),
        );
        self.write_active_profile_and_reload(&updated)?;
        self.active_profile = Some(updated.clone());
        let (confirmed, confirmed_stage) = self.sync_runtime_dpi(
            &updated,
            RuntimeDpi {
                sensor_dpi: Some(target),
                active_stage: Some(stage as u8),
            },
        )?;
        lxhub_hidpp::diag::debug_line(
            "dpi",
            &format!(
                "set_dpi_confirmed done: confirmed={confirmed} stage={confirmed_stage} snapshot_active_stage={}",
                self.snapshot.active_stage
            ),
        );
        Ok(confirmed)
    }

    /// Selects a 0-based DPI slot on the mouse without modifying the profile's
    /// stored default-slot byte. The snapshot follows the value the sensor
    /// actually reports.
    pub fn set_active_stage(&mut self, index: u8) -> Result<(), String> {
        let profile = self.active_profile.clone();
        let level = profile
            .as_ref()
            .and_then(|profile| profile.dpi_levels.get(usize::from(index)).copied());
        if let Some(profile) = profile.as_ref() {
            let last = profile.dpi_levels.len().saturating_sub(1);
            if usize::from(index) > last {
                return Err("invalid DPI stage".into());
            }
        }
        if self.snapshot.has_onboard_profiles {
            OnboardProfiles::set_current_dpi_index(self.hidpp()?.client_mut(), index)
                .map_err(|err| err.to_string())?;
        }
        let reported = if self.snapshot.has_dpi {
            self.read_sensor_dpi()
        } else {
            None
        };
        let value = reported.or_else(|| level.map(|level| level.x));
        lxhub_hidpp::diag::debug_line(
            "dpi",
            &format!(
                "set_active_stage(index={index}) sensor_dpi={reported:?} profile_level={:?}",
                level.map(|level| level.x)
            ),
        );
        self.snapshot.active_stage = index;
        if let Some(value) = value {
            self.snapshot.current_dpi = value;
        }
        Ok(())
    }

    /// Edits one stored DPI slot and reloads the profile, then re-selects the
    /// live slot that was active before the edit. Editing the active slot
    /// applies the new value; editing any other slot leaves live DPI alone.
    pub fn edit_stage_dpi(&mut self, stage: u8, dpi: u16) -> Result<(), String> {
        let runtime = self.capture_runtime_dpi();
        self.prepare_writable_profile("DPI stage", runtime)?;
        let dpi = self.round_to_supported_dpi(dpi);
        let to_write = {
            let profile = self
                .active_profile
                .as_ref()
                .ok_or("no active profile is loaded")?;
            let mut next = profile.clone();
            let level = next
                .dpi_levels
                .get_mut(usize::from(stage))
                .ok_or("invalid DPI stage")?;
            level.x = dpi;
            level.y = dpi;
            next
        };
        lxhub_hidpp::diag::debug_line(
            "dpi",
            &format!(
                "edit_stage_dpi(stage={stage}, dpi={dpi}) runtime={runtime:?} default_slot={:?} stages={:?}",
                to_write
                    .dpi_levels
                    .iter()
                    .position(|level| level.is_default),
                to_write
                    .dpi_levels
                    .iter()
                    .map(|level| level.x)
                    .collect::<Vec<_>>()
            ),
        );
        self.write_active_profile_and_reload(&to_write)?;
        let _ = self.sync_runtime_dpi(&to_write, runtime)?;
        self.active_profile = Some(to_write);
        Ok(())
    }

    pub fn set_rate(&mut self, rate: PollingRate) -> Result<(), String> {
        if !self.snapshot.has_report_rate {
            return Err("this device has no adjustable report rate".into());
        }
        if !self.snapshot.capabilities.supports_rate(rate) {
            return Err(format!(
                "{} Hz is not supported by this device",
                rate.as_hz()
            ));
        }
        self.hidpp()?
            .set_report_rate(rate)
            .map_err(|err| err.to_string())?;
        self.snapshot.current_rate = rate;
        Ok(())
    }

    pub fn assign_action(&mut self, button: u8, layer: u8, token: &str) -> Result<(), String> {
        let action = token_to_action(token).ok_or_else(|| format!("unknown action '{token}'"))?;
        self.assign_binding(button, layer, action)
    }

    pub fn assign_keybind(
        &mut self,
        button: u8,
        layer: u8,
        binding: KeyboardBinding,
    ) -> Result<(), String> {
        self.assign_binding(button, layer, ButtonAction::Keyboard(binding))
    }

    /// Writes one binding into the primary (`layer == 0`) or G-Shift (`layer == 1`)
    /// table and mirrors both tables back into the snapshot.
    ///
    /// Software macro actions are stored in the local macro binding table while
    /// onboard memory receives a reserved keyboard trigger marker. Assigning a
    /// regular action removes the macro entry; `clear_macro_binding` restores
    /// the hardware action that was active before the macro was assigned.
    fn assign_binding(
        &mut self,
        button: u8,
        layer: u8,
        action: ButtonAction,
    ) -> Result<(), String> {
        if layer > 1 {
            return Err(format!("binding layer {layer} is not supported"));
        }
        if layer == 1 && !self.snapshot.capabilities.has_gshift {
            return Err("this device has no G-Shift layer".into());
        }
        if button == 0 || button > self.snapshot.capabilities.button_count {
            return Err(format!("button {button} is out of range"));
        }
        let model_id = self.snapshot.model_id.clone();
        let existing_binding = match self.active_profile.as_ref() {
            Some(profile) => {
                let list = if layer == 0 {
                    &profile.buttons
                } else {
                    &profile.gshift_buttons
                };
                list.iter()
                    .find(|assignment| assignment.button == button)
                    .map(|assignment| assignment.action.clone())
            }
            None => {
                let list = if layer == 0 {
                    &self.snapshot.buttons
                } else {
                    &self.snapshot.gshift_buttons
                };
                list.iter()
                    .find(|assignment| assignment.button == button)
                    .map(|assignment| assignment.action.clone())
            }
        };
        let profile_writable = self.snapshot.has_onboard_profiles
            && lxhub_hidpp::profiles::supports_write(self.profile_format);
        if !profile_writable {
            return self.assign_binding_via_reprog(
                button,
                layer,
                &action,
                existing_binding.as_ref(),
                &model_id,
                self.snapshot.active_profile_slot,
            );
        }
        let runtime_dpi = self.capture_runtime_dpi();
        lxhub_hidpp::diag::debug_line(
            "assign_binding",
            &format!(
                "button={button} layer={layer} action={action:?} runtime_dpi={runtime_dpi:?} slot={} format={}",
                self.snapshot.active_profile_slot, self.profile_format
            ),
        );
        self.prepare_writable_profile("button binding", runtime_dpi)?;
        let profile_slot = self.snapshot.active_profile_slot;
        let mut store = MacroBindingStore::load_default();
        let macro_id = match &action {
            ButtonAction::Macro(id) => Some(id.clone()),
            _ => None,
        };
        let previous = if macro_id.is_some() {
            store
                .get(&model_id, profile_slot, button, layer)
                .and_then(|entry| entry.previous.clone())
                .or_else(|| {
                    existing_binding
                        .clone()
                        .filter(|current| !matches!(current, ButtonAction::Macro(_)))
                })
        } else {
            None
        };
        let original_profile = self.active_profile.clone();
        let profile = self
            .active_profile
            .as_mut()
            .ok_or("no active profile is loaded")?;
        let assignments = if layer == 0 {
            &mut profile.buttons
        } else {
            &mut profile.gshift_buttons
        };
        assignments.retain(|assignment| assignment.button != button);
        if action != ButtonAction::Disabled {
            assignments.push(ButtonAssignment::new(button, action.clone()));
        }
        assignments.sort_by_key(|assignment| assignment.button);
        let mut to_write = profile.clone();
        self.preserve_live_dpi_in_profile(&mut to_write, runtime_dpi);
        lxhub_hidpp::diag::debug_line(
            "assign_binding",
            &format!(
                "writing profile: active_dpi={} default_stage={:?} stages={:?} runtime_dpi={runtime_dpi:?}",
                to_write.active_dpi,
                to_write
                    .dpi_levels
                    .iter()
                    .position(|level| level.is_default),
                to_write
                    .dpi_levels
                    .iter()
                    .map(|level| level.x)
                    .collect::<Vec<_>>()
            ),
        );
        if let Err(err) = self.write_active_profile_and_reload(&to_write) {
            self.active_profile = original_profile;
            return Err(err);
        }
        self.active_profile = Some(to_write.clone());
        // Re-select the live 0-based stage after the reload; the profile's
        // default-slot byte was left untouched so a later profile switch still
        // lands where the user configured it.
        self.restore_runtime_dpi(&to_write, runtime_dpi)?;
        lxhub_hidpp::diag::debug_line(
            "assign_binding",
            &format!(
                "done: snapshot_dpi={} snapshot_stage={} sector_header={:?}",
                self.snapshot.current_dpi,
                self.snapshot.active_stage,
                lxhub_hidpp::profiles::encode_profile(
                    self.profile_format,
                    &to_write,
                    self.sector_size
                )
                .map(|sector| sector[..13].to_vec())
            ),
        );
        if let Some(macro_id) = macro_id {
            store.set(MacroBindingEntry {
                model_id,
                profile_slot,
                button,
                layer,
                macro_id,
                previous,
            });
        } else {
            store.remove(&model_id, profile_slot, button, layer);
        }
        store.save_default()?;
        self.snapshot.buttons = to_write.buttons.clone();
        self.snapshot.gshift_buttons = to_write.gshift_buttons.clone();
        Ok(())
    }

    /// Runtime remapping through `0x1b04 setCidReporting` for mice without a
    /// writable onboard profile. Only actions that map to a control ID the
    /// device knows can be delivered this way; keyboard keys and macros stay
    /// onboard-profile-only, matching the protocol's own limitation.
    fn assign_binding_via_reprog(
        &mut self,
        button: u8,
        layer: u8,
        action: &ButtonAction,
        existing: Option<&ButtonAction>,
        model_id: &str,
        profile_slot: u8,
    ) -> Result<(), String> {
        if self.reprog_controls.is_empty() {
            return Err(format!(
                "this mouse has no writable onboard profile memory and exposes no HID++ 0x1b04 \
                 controls; button {button} was not changed"
            ));
        }
        let source = self
            .reprog_button_sources
            .get(&(layer, button))
            .copied()
            .or_else(|| {
                existing.and_then(|action| self.find_reprog_cid(&action_to_reprog_cids(action)))
            })
            .ok_or_else(|| {
                format!(
                    "cannot determine the HID++ control ID for button {button}; button was not changed"
                )
            })?;
        self.reprog_button_sources.insert((layer, button), source);
        let target_candidates = action_to_reprog_cids(action);
        let target = self
            .find_reprog_cid(&target_candidates)
            .or_else(|| target_candidates.first().copied())
            .ok_or_else(|| {
                "this action cannot be remapped through HID++ 0x1b04; it needs a writable onboard profile"
                    .to_string()
            })?;
        self.hidpp()?
            .set_reprog_control_reporting(
                source,
                ReportingChange {
                    remap: Some(target),
                    ..Default::default()
                },
            )
            .map_err(|err| format!("0x1b04 remap failed: {err}"))?;
        if let Some(state) = self
            .reprog_controls
            .iter_mut()
            .find(|state| state.info.cid == source)
            && let Some(reporting) = state.reporting.as_mut()
        {
            reporting.remap = Some(target);
        }
        if let Some(profile) = self.active_profile.as_mut() {
            let assignments = if layer == 0 {
                &mut profile.buttons
            } else {
                &mut profile.gshift_buttons
            };
            assignments.retain(|assignment| assignment.button != button);
            if *action != ButtonAction::Disabled {
                assignments.push(ButtonAssignment::new(button, action.clone()));
            }
            assignments.sort_by_key(|assignment| assignment.button);
            let buttons = profile.buttons.clone();
            let gshift = profile.gshift_buttons.clone();
            self.snapshot.buttons = buttons;
            self.snapshot.gshift_buttons = gshift;
            if matches!(action, ButtonAction::Macro(_)) {
                let mut store = MacroBindingStore::load_default();
                store.remove(model_id, profile_slot, button, layer);
                store.save_default()?;
            }
        }
        Ok(())
    }

    fn find_reprog_cid(&self, candidates: &[ControlNumber]) -> Option<ControlNumber> {
        candidates.iter().copied().find(|cid| {
            self.reprog_controls
                .iter()
                .any(|state| state.info.cid == *cid)
        })
    }

    /// Restores a binding after its macro was deleted; the store entry is
    /// already gone, so `previous` comes from the removed entry.
    pub fn restore_macro_binding(
        &mut self,
        button: u8,
        layer: u8,
        previous: Option<ButtonAction>,
    ) -> Result<(), String> {
        self.assign_binding(button, layer, previous.unwrap_or(ButtonAction::Disabled))
    }

    /// Removes a macro binding and restores the hardware action it replaced
    /// (or disables the slot when no previous action was recorded).
    pub fn clear_macro_binding(&mut self, button: u8, layer: u8) -> Result<(), String> {
        let model_id = self.snapshot.model_id.clone();
        let profile_slot = self.snapshot.active_profile_slot;
        let store = MacroBindingStore::load_default();
        let previous = store
            .get(&model_id, profile_slot, button, layer)
            .and_then(|entry| entry.previous.clone())
            .unwrap_or(ButtonAction::Disabled);
        self.assign_binding(button, layer, previous)
    }

    pub fn read_all_profiles(&mut self) -> Result<Vec<Profile>, String> {
        let format = self.profile_format;
        let size = self.sector_size;
        let model_id = self.snapshot.model_id.clone();
        let store = MacroBindingStore::load_default();
        let mut profiles = Vec::new();
        if self.active_read_only {
            let entries = self.factory_directory.clone();
            for (slot, entry) in entries.iter().enumerate() {
                if !entry.enabled {
                    continue;
                }
                let profile = self.hidpp().and_then(|dev| {
                    dev.read_profile_checked(format, entry.sector_id, size, false)
                        .map_err(|err| err.to_string())
                });
                if let Ok(mut profile) = profile {
                    profile.index = slot as u8;
                    crate::macro_bindings::apply_macro_bindings(
                        &mut profile,
                        &store,
                        &model_id,
                        slot as u8,
                    );
                    profiles.push(profile);
                }
            }
        } else {
            let sector_ids = self.sectors.clone();
            let directory = self.directory.clone();
            for (slot, sector) in sector_ids.into_iter().enumerate() {
                // Disabled directory entries are deleted profiles and never listed.
                if directory.get(slot).is_some_and(|entry| !entry.enabled) {
                    continue;
                }
                let profile = self.hidpp().and_then(|dev| {
                    dev.read_profile(format, sector, size)
                        .map_err(|err| err.to_string())
                });
                if let Ok(mut profile) = profile {
                    profile.index = slot as u8;
                    crate::macro_bindings::apply_macro_bindings(
                        &mut profile,
                        &store,
                        &model_id,
                        slot as u8,
                    );
                    profiles.push(profile);
                }
            }
        }
        if profiles.is_empty() {
            return Err("no readable onboard profile found".into());
        }
        self.profiles = profiles.clone();
        Ok(profiles)
    }

    pub fn activate_profile(&mut self, slot: u8) -> Result<(), String> {
        let runtime = self.capture_runtime_dpi();
        self.prepare_writable_profile("profile switch", runtime)?;
        if self
            .directory
            .get(usize::from(slot))
            .is_some_and(|entry| !entry.enabled)
        {
            return Err("this profile slot is disabled".into());
        }
        let sector = self
            .sectors
            .get(usize::from(slot))
            .copied()
            .ok_or("unknown profile slot")?;
        let format = self.profile_format;
        let size = self.sector_size;
        let mut profile = self
            .hidpp()?
            .read_profile(format, sector, size)
            .map_err(|err| err.to_string())?;
        profile.index = slot;
        let store = MacroBindingStore::load_default();
        crate::macro_bindings::apply_macro_bindings(
            &mut profile,
            &store,
            &self.snapshot.model_id,
            slot,
        );
        self.reload_onboard_profile_at(slot)?;
        self.active_sector = Some(sector);
        self.active_profile = Some(profile.clone());
        self.snapshot.active_profile_slot = slot;
        self.snapshot.buttons = profile.buttons.clone();
        self.snapshot.gshift_buttons = profile.gshift_buttons.clone();
        self.snapshot.active_profile_name = profile_name(&profile, slot);
        // The device switches profiles on its own too; read the live sensor
        // and sync the snapshot to the slot the firmware actually selected.
        let _ = self.sync_runtime_dpi(
            &profile,
            RuntimeDpi {
                sensor_dpi: None,
                active_stage: None,
            },
        )?;
        Ok(())
    }

    pub fn set_smart_shift(&mut self, mode: u8, threshold: u8) -> Result<(), String> {
        if !self.snapshot.capabilities.has_smartshift {
            return Err("this device has no SmartShift wheel".into());
        }
        let state = SmartShiftState {
            mode: SmartShiftMode::from_byte(mode),
            threshold: threshold.min(50),
        };
        self.hidpp()?
            .set_smart_shift(state)
            .map_err(|err| err.to_string())?;
        self.snapshot.smartshift_mode = state.mode.as_byte();
        self.snapshot.smartshift_threshold = state.threshold;
        Ok(())
    }

    pub fn set_wheel_mode(&mut self, hi_res: bool, inverted: bool) -> Result<(), String> {
        if !self.snapshot.has_hi_res_wheel {
            return Err("this device has no HiRes wheel control".into());
        }
        let device = self.hidpp()?;
        let current = device.hi_res_wheel_mode().unwrap_or(HiResWheelMode {
            target: true,
            hi_res: false,
            inverted: false,
        });
        let mode = HiResWheelMode {
            hi_res,
            inverted,
            ..current
        };
        device
            .set_hi_res_wheel_mode(mode)
            .map_err(|err| err.to_string())?;
        self.snapshot.wheel_hi_res = mode.hi_res;
        self.snapshot.wheel_inverted = mode.inverted;
        Ok(())
    }

    /// Writes one per-zone static color frame used by live lighting automation.
    pub fn apply_live_frame(&mut self, colors: &[RgbColor]) -> Result<(), String> {
        if !self.snapshot.capabilities.supports_rgb() {
            return Err("this device has no RGB lighting".into());
        }
        let zones = usize::from(self.snapshot.capabilities.rgb_zones);
        if colors.len() != zones {
            return Err(format!(
                "live lighting frame has {} zone(s), device exposes {zones}",
                colors.len()
            ));
        }
        for (zone, color) in colors.iter().enumerate() {
            self.apply_live_effect(zone as u8, &LightingEffect::Static(*color))?;
            if zone + 1 < colors.len() {
                // Controllers drop closely spaced effect reports.
                std::thread::sleep(FRAME_GAP);
            }
        }
        Ok(())
    }

    /// Turns off every RGB zone previously driven by live lighting.
    pub fn clear_live_frame(&mut self) -> Result<(), String> {
        if !self.snapshot.capabilities.supports_rgb() {
            return Ok(());
        }
        let zones = self.snapshot.capabilities.rgb_zones;
        for zone in 0..zones {
            if let Err(err) = self.apply_live_effect(zone, &LightingEffect::Off) {
                // A zone that does not advertise an off/black effect is skipped
                // safely; other zones still turn off.
                if !err.contains("not supported") && !err.contains("not present") {
                    return Err(err);
                }
            }
            if zone + 1 < zones {
                std::thread::sleep(FRAME_GAP);
            }
        }
        Ok(())
    }

    pub fn set_game_mode(&mut self, enabled: bool) -> Result<(), String> {
        if !self
            .snapshot
            .capabilities
            .keyboard()
            .is_some_and(|keyboard| keyboard.supports_game_mode())
        {
            return Err("this keyboard has no Game Mode".into());
        }
        self.hidpp()?
            .set_game_mode(enabled)
            .map_err(|err| err.to_string())?;
        self.snapshot.game_mode = enabled;
        Ok(())
    }

    pub fn set_g_key(&mut self, key: u8, pressed: bool) -> Result<(), String> {
        let g_key_count = self
            .snapshot
            .capabilities
            .keyboard()
            .map(|keyboard| keyboard.g_key_count)
            .unwrap_or(0);
        if key >= g_key_count {
            return Err(format!("G-key index {key} is out of range"));
        }
        self.hidpp()?
            .set_g_key_state(key, pressed)
            .map_err(|err| err.to_string())?;
        let slot = usize::from(key);
        if self.snapshot.g_key_states.len() <= slot {
            self.snapshot.g_key_states.resize(slot + 1, false);
        }
        self.snapshot.g_key_states[slot] = pressed;
        Ok(())
    }

    pub fn set_m_key(&mut self, key: u8, pressed: bool) -> Result<(), String> {
        let m_key_count = self.snapshot.m_key_count;
        if key >= m_key_count {
            return Err(format!("M-key index {key} is out of range"));
        }
        self.hidpp()?
            .set_m_key_state(key, pressed)
            .map_err(|err| err.to_string())?;
        let slot = usize::from(key);
        if self.snapshot.m_key_states.len() <= slot {
            self.snapshot.m_key_states.resize(slot + 1, false);
        }
        self.snapshot.m_key_states[slot] = pressed;
        Ok(())
    }

    pub fn set_per_key_color(&mut self, zone: u8, r: u8, g: u8, b: u8) -> Result<(), String> {
        if !self
            .snapshot
            .capabilities
            .keyboard()
            .is_some_and(|keyboard| keyboard.has_per_key_rgb)
        {
            return Err("this keyboard has no per-key RGB controller".into());
        }
        let legacy = self.per_key_mode == PerKeyMode::Legacy;
        if (zone == 0x00 || zone == 0xFF) && !(legacy && zone == 0x00) {
            return Err(format!("per-key zone ID 0x{zone:02X} is reserved"));
        }
        match self.per_key_mode {
            PerKeyMode::None => return Err("this keyboard has no per-key RGB controller".into()),
            PerKeyMode::V2 => {
                if !self.snapshot.per_key_zones.contains(&zone) {
                    return Err(format!(
                        "per-key zone {zone} is not present on this keyboard"
                    ));
                }
            }
            PerKeyMode::Legacy => {
                if zone != 0 {
                    return Err(
                        "this keyboard uses legacy HID++ 0x8080, which only supports the whole-keyboard zone"
                            .into(),
                    );
                }
            }
        }
        let color = RgbColor::new(r, g, b);
        self.apply_per_key_color_hardware(zone, color)?;
        if let Some(existing) = self
            .snapshot
            .per_key_colors
            .iter_mut()
            .find(|entry| entry.zone == zone)
        {
            existing.color = color;
        } else {
            self.snapshot
                .per_key_colors
                .push(PerKeyColorState { zone, color });
            self.snapshot.per_key_colors.sort_by_key(|entry| entry.zone);
        }
        let key = self.lighting_key();
        lighting_store::save_per_key_color(&key, zone, color).map_err(|err| {
            format!("per-key color applied, but saving settings failed: {err}")
        })
    }

    fn apply_backlight_state(
        &mut self,
        state: lxhub_hidpp::features::backlight::BacklightState,
    ) {
        self.snapshot.keyboard_brightness =
            lxhub_hidpp::features::backlight::level_to_percentage(
                state.current_level,
                state.nb_levels,
            );
        self.snapshot.keyboard_backlight = Some(backlight_state_snapshot(&state));
    }

    pub fn set_keyboard_brightness(&mut self, brightness: u8) -> Result<(), String> {
        let clamped = brightness.min(100);
        let device = self.hidpp()?;
        if !device.has_backlight() {
            return Err("this keyboard has no adjustable backlight".into());
        }
        let state = device
            .set_keyboard_brightness(clamped)
            .map_err(|err| err.to_string())?;
        self.apply_backlight_state(state);
        Ok(())
    }

    /// Switches the 0x1982 backlight between automatic (ambient light) and
    /// held manual mode.
    pub fn set_keyboard_backlight_mode(&mut self, automatic: bool) -> Result<(), String> {
        let device = self.hidpp()?;
        let state = device
            .set_keyboard_backlight_mode(automatic)
            .map_err(|err| err.to_string())?;
        self.apply_backlight_state(state);
        Ok(())
    }

    /// Toggles 0x1982 battery power saving for the backlight.
    pub fn set_keyboard_backlight_power_save(&mut self, enabled: bool) -> Result<(), String> {
        let device = self.hidpp()?;
        let state = device
            .set_keyboard_backlight_power_save(enabled)
            .map_err(|err| err.to_string())?;
        self.apply_backlight_state(state);
        Ok(())
    }

    /// Sets the 0x1982 backlight fade-out duration in seconds.
    pub fn set_keyboard_backlight_duration(&mut self, seconds: u16) -> Result<(), String> {
        let device = self.hidpp()?;
        let state = device
            .set_keyboard_backlight_duration(seconds)
            .map_err(|err| err.to_string())?;
        self.apply_backlight_state(state);
        Ok(())
    }

    /// Sets hardware brightness (0..=100) through HID++ 0x8040 and updates the
    /// snapshot with the verified readback.
    pub fn set_hardware_brightness(&mut self, percent: u8) -> Result<(), String> {
        if !self.snapshot.capabilities.has_brightness_control {
            return Err("this device has no HID++ brightness control".into());
        }
        let actual = self.apply_hardware_brightness(percent.min(100))?;
        self.snapshot.hardware_brightness = actual;
        Ok(())
    }
}

/// Control-ID candidates for the actions `0x1b04 setCidReporting` can remap
/// natively. Keyboard shortcuts and macros have no control ID and require an
/// onboard profile table instead.
fn action_to_reprog_cids(action: &ButtonAction) -> Vec<ControlNumber> {
    match action {
        ButtonAction::Mouse(mouse) => match mouse {
            MouseAction::Left => vec![CID_LEFT],
            MouseAction::Right => vec![CID_RIGHT],
            MouseAction::Middle => vec![CID_MIDDLE],
            MouseAction::Back => vec![
                CID_BACK,
                CID_BACK_MULTIPLATFORM,
                CID_BACK_MULTIPLATFORM_ALT,
                CID_BACK_GENERIC,
            ],
            MouseAction::Forward => vec![CID_FORWARD, CID_FORWARD_MULTIPLATFORM],
            MouseAction::ScrollLeft => vec![CID_TILT_LEFT],
            MouseAction::ScrollRight => vec![CID_TILT_RIGHT],
            _ => Vec::new(),
        },
        ButtonAction::Media(media) => vec![match media {
            lxhub_core::MediaKey::PlayPause => CID_PLAY_PAUSE,
            lxhub_core::MediaKey::Stop => return Vec::new(),
            lxhub_core::MediaKey::Next => CID_NEXT_TRACK,
            lxhub_core::MediaKey::Previous => CID_PREVIOUS_TRACK,
            lxhub_core::MediaKey::VolumeUp => CID_VOLUME_UP,
            lxhub_core::MediaKey::VolumeDown => CID_VOLUME_DOWN,
            lxhub_core::MediaKey::Mute => CID_MUTE,
        }],
        _ => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::messages::DeviceSnapshot;

    fn test_session() -> Session {
        Session {
            device: None,
            battery_caps: None,
            snapshot: DeviceSnapshot::default(),
            profile_format: 0,
            sector_size: 0,
            profile_count: 0,
            sectors: Vec::new(),
            directory: Vec::new(),
            factory_directory: Vec::new(),
            user_directory_present: false,
            active_sector: None,
            active_profile: None,
            active_read_only: false,
            profiles: Vec::new(),
            audio: None,
            reprog_controls: Vec::new(),
            reprog_button_sources: std::collections::HashMap::new(),
            lighting_info: None,
            lighting_lease: None,
            supported_dpi: Vec::new(),
            per_key_mode: crate::session::PerKeyMode::None,
        }
    }

    #[test]
    fn smart_shift_rejects_hires_only_device() {
        let mut session = test_session();
        session.snapshot.capabilities.has_smartshift = false;
        session.snapshot.has_hi_res_wheel = true;
        let err = session.set_smart_shift(1, 20).unwrap_err();
        assert_eq!(err, "this device has no SmartShift wheel");
    }

    #[test]
    fn wheel_mode_rejects_smartshift_only_device() {
        let mut session = test_session();
        session.snapshot.capabilities.has_smartshift = true;
        session.snapshot.has_hi_res_wheel = false;
        let err = session.set_wheel_mode(true, false).unwrap_err();
        assert_eq!(err, "this device has no HiRes wheel control");
    }

    #[test]
    fn wheel_controls_reject_device_without_either_feature() {
        let mut session = test_session();
        session.snapshot.capabilities.has_smartshift = false;
        session.snapshot.has_hi_res_wheel = false;
        assert!(session.set_smart_shift(0, 10).is_err());
        assert!(session.set_wheel_mode(false, true).is_err());
    }

    #[test]
    fn m_key_rejects_out_of_range_index_before_hidpp() {
        let mut session = test_session();
        session.snapshot.m_key_count = 3;
        let err = session.set_m_key(3, true).unwrap_err();
        assert_eq!(err, "M-key index 3 is out of range");
    }

    #[test]
    fn per_key_rejects_missing_capability_and_sentinels_before_hidpp() {
        let mut session = test_session();
        let err = session.set_per_key_color(4, 1, 2, 3).unwrap_err();
        assert_eq!(err, "this keyboard has no per-key RGB controller");

        session.snapshot.capabilities.keyboard = Some(lxhub_core::KeyboardCapabilities {
            has_per_key_rgb: true,
            ..lxhub_core::KeyboardCapabilities::default()
        });
        for zone in [0x00, 0xFF] {
            let err = session.set_per_key_color(zone, 1, 2, 3).unwrap_err();
            assert!(err.contains("reserved"));
        }
    }
}
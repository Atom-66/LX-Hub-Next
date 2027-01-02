//! Mutating operations on a live [`Session`], kept in their own file to keep
//! each module focused. All methods block and run on the worker thread only.

use lxhub_core::{
    ButtonAction, ButtonAssignment, KeyboardBinding, LightingEffect, MouseAction, PollingRate,
    Profile, RgbColor,
};
use lxhub_hidpp::features::hi_res_wheel::HiResWheelMode;
use lxhub_hidpp::features::onboard::{
    CurrentProfile, OnboardMode, OnboardProfiles, ProfileDirectoryEntry,
};
use lxhub_hidpp::features::reprog_controls::{
    CID_BACK, CID_BACK_GENERIC, CID_BACK_MULTIPLATFORM, CID_BACK_MULTIPLATFORM_ALT, CID_FORWARD,
    CID_FORWARD_MULTIPLATFORM, CID_LEFT, CID_MIDDLE, CID_MUTE, CID_NEXT_TRACK, CID_PLAY_PAUSE,
    CID_PREVIOUS_TRACK, CID_RIGHT, CID_TILT_LEFT, CID_TILT_RIGHT, CID_VOLUME_DOWN, CID_VOLUME_UP,
    CidReportingChange, ControlId,
};
use lxhub_hidpp::features::smart_shift::{SmartShiftMode, SmartShiftState};
use lxhub_hidpp::profiles::manage;
use lxhub_hidpp::{HidppDevice, HidrawTransport};

use crate::actions::token_to_action;
use crate::macro_bindings::{MacroBindingEntry, MacroBindingStore};
use crate::session::Session;
use crate::session_probe::profile_name;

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
    /// read-back leaves the acknowledged write standing, like OpenLogi.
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
    fn capture_live_dpi(&mut self) -> (Option<u16>, Option<u8>) {
        let dpi = self.read_sensor_dpi();
        let stage = self
            .hidpp()
            .ok()
            .and_then(|device| OnboardProfiles::get_current_dpi_index(device.client_mut()).ok());
        (dpi, stage)
    }

    /// Merges the live sensor DPI and active stage index into `profile` before
    /// the sector is encoded, so writing a button binding never stores stale
    /// DPI stages or changes the active stage behind the user's back.
    fn apply_live_dpi_to_profile(&self, profile: &mut Profile, live: (Option<u16>, Option<u8>)) {
        if profile.dpi_levels.is_empty() {
            return;
        }
        let index = live
            .1
            .map(usize::from)
            .filter(|index| *index < profile.dpi_levels.len())
            .or_else(|| profile.dpi_levels.iter().position(|level| level.is_default))
            .unwrap_or_else(|| {
                usize::from(profile.active_dpi).min(profile.dpi_levels.len().saturating_sub(1))
            });
        let dpi = live
            .0
            .unwrap_or_else(|| profile.dpi_levels[index].x);
        for (position, level) in profile.dpi_levels.iter_mut().enumerate() {
            level.is_default = position == index;
            if position == index {
                level.x = dpi;
                level.y = dpi;
            }
        }
        profile.active_dpi = index as u8;
    }

    /// Restores the exact DPI and stage index read before an onboard reload and
    /// updates the snapshot from the read-back value.
    fn restore_runtime_dpi(
        &mut self,
        profile: &Profile,
        live: (Option<u16>, Option<u8>),
    ) -> Result<(), String> {
        if !self.snapshot.has_dpi || profile.dpi_levels.is_empty() {
            return Ok(());
        }
        let index = live
            .1
            .map(usize::from)
            .filter(|index| *index < profile.dpi_levels.len())
            .or_else(|| profile.dpi_levels.iter().position(|level| level.is_default))
            .unwrap_or_else(|| {
                usize::from(profile.active_dpi).min(profile.dpi_levels.len().saturating_sub(1))
            });
        OnboardProfiles::set_current_dpi_index(self.hidpp()?.client_mut(), index as u8)
            .map_err(|err| format!("restoring DPI stage index {index} failed: {err}"))?;
        let target = live
            .0
            .unwrap_or_else(|| profile.dpi_levels[index].x);
        let confirmed = self.set_sensor_dpi_verified(target)?;
        self.snapshot.current_dpi = confirmed;
        self.snapshot.active_stage = index as u8;
        self.snapshot.dpi_stages = profile.dpi_levels.clone();
        Ok(())
    }

    /// Switches the mouse to onboard mode, forcing a host→onboard round trip so
    /// the firmware reloads the active profile sector, then selects `slot`.
    ///
    /// Writing flash alone does not apply button tables on a mouse that was
    /// left in host mode (for example by G HUB); the mode bounce mirrors what
    /// Logitech's own software and OpenGHub do after a profile write.
    pub(crate) fn reload_onboard_profile_at(&mut self, slot: u8) -> Result<(), String> {
        if !self.snapshot.has_onboard_profiles {
            return Ok(());
        }
        let number = slot.saturating_add(1);
        let device = self.hidpp()?;
        let client = device.client_mut();
        let mode = OnboardProfiles::get_mode(client).ok();
        if matches!(mode, Some(OnboardMode::Onboard)) {
            let _ = OnboardProfiles::set_mode(client, OnboardMode::Host);
        }
        OnboardProfiles::set_mode(client, OnboardMode::Onboard).map_err(|err| {
            format!("failed to select onboard mode (HID++ 0x8100 setMode): {err}")
        })?;
        OnboardProfiles::set_current_profile(client, CurrentProfile { bank: 0, number })
            .map_err(|err| {
                format!(
                    "failed to activate onboard profile {number} (HID++ 0x8100 setCurrentProfile): {err}"
                )
            })?;
        Ok(())
    }

    /// Seeds a writable user profile from the loaded factory profile and writes
    /// a sealed directory, so the first button edit on a fresh mouse (or one
    /// whose directory was never written) succeeds instead of refusing writes.
    fn migrate_profile_to_writable(&mut self) -> Result<(), String> {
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
        let mut profile = match self.active_profile.clone() {
            Some(profile) => profile,
            None => {
                let range = self.snapshot.capabilities.dpi;
                manage::default_profile(0, range)
            }
        };
        profile.index = 0;
        if profile.name.trim().is_empty() {
            profile.name = "Profile 1".into();
        }
        let sector = 1u16;
        let entries = vec![ProfileDirectoryEntry {
            sector_id: sector,
            enabled: true,
        }];
        {
            let device = self.hidpp()?;
            device
                .write_profile(format, sector, size, &profile)
                .map_err(|err| {
                    format!(
                        "failed to write user profile (format {format}, sector 0x{sector:04x}): {err}"
                    )
                })?;
            manage::write_directory(device.client_mut(), &entries, size).map_err(|err| {
                format!("failed to write profile directory (sector 0x0000): {err}")
            })?;
        }
        self.directory = entries;
        self.sectors = vec![sector];
        self.active_sector = Some(sector);
        self.active_profile = Some(profile.clone());
        self.active_read_only = false;
        self.snapshot.active_profile_slot = 0;
        self.snapshot.active_profile_name = profile_name(&profile, 0);
        self.snapshot.buttons = profile.buttons.clone();
        self.snapshot.gshift_buttons = profile.gshift_buttons.clone();
        self.snapshot.dpi_stages = profile.dpi_levels.clone();
        self.reload_onboard_profile_at(0)?;
        Ok(())
    }

    /// Ensures the session has a writable onboard profile, migrating from a
    /// read-only factory profile when needed.
    pub(crate) fn prepare_writable_profile(&mut self, action: &str) -> Result<(), String> {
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
            self.migrate_profile_to_writable()?;
        }
        self.ensure_writable(action)
    }

    /// Compares the requested button tables with the profile the mouse stored.
    ///
    /// Software macros are encoded in onboard memory as reserved keyboard
    /// marker keys, so the requested profile is normalised the same way before
    /// comparing it with the decoded readback. Each mismatch reports the exact
    /// requested and stored four-byte binding from the sector.
    fn binding_mismatches(
        requested: &Profile,
        stored: &Profile,
        raw_sector: &[u8],
    ) -> Vec<String> {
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
                        lxhub_core::macro_marker_binding(button, layer)
                            .map(ButtonAction::Keyboard)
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

    /// Writes the active profile, verifies the device stored the button tables,
    /// and reloads the onboard profile so the hardware applies them immediately.
    pub(crate) fn write_active_profile_and_reload(
        &mut self,
        profile: &Profile,
    ) -> Result<(), String> {
        let sector = self
            .active_sector
            .ok_or("active profile has no onboard sector")?;
        let format = self.profile_format;
        let size = self.sector_size;
        let slot = self.snapshot.active_profile_slot;
        {
            let device = self.hidpp()?;
            device
                .write_profile(format, sector, size, profile)
                .map_err(|err| {
                    format!(
                        "failed to write onboard profile (format {format}, sector 0x{sector:04x}, profile slot {}): {err}",
                        slot.saturating_add(1)
                    )
                })?;
            let raw = OnboardProfiles::read_sector(device.client_mut(), sector, size).map_err(
                |err| {
                    format!(
                        "onboard profile readback failed (format {format}, sector 0x{sector:04x}): {err}"
                    )
                },
            )?;
            let readback = lxhub_hidpp::profiles::decode_profile(format, &raw).map_err(|err| {
                format!(
                    "onboard profile readback decode failed (format {format}, sector 0x{sector:04x}): {err}"
                )
            })?;
            let mismatches = Self::binding_mismatches(profile, &readback, &raw);
            if !mismatches.is_empty() {
                let message = format!(
                    "the mouse did not store the requested button bindings (format {format}, sector 0x{sector:04x}, profile slot {}): {}",
                    slot.saturating_add(1),
                    mismatches.join("; ")
                );
                eprintln!("LX-Hub-Next: {message}");
                return Err(message);
            }
        }
        self.reload_onboard_profile_at(slot)?;
        Ok(())
    }

    pub fn set_dpi(&mut self, dpi: u16) -> Result<(), String> {
        self.set_dpi_confirmed(dpi).map(|_| ())
    }

    /// Sets and confirms sensor DPI, then stores the confirmed value in the
    /// active onboard profile stage so profile switches and restarts keep it.
    pub fn set_dpi_confirmed(&mut self, dpi: u16) -> Result<u16, String> {
        if !self.snapshot.has_dpi {
            return Err("this device has no adjustable DPI control".into());
        }
        let onboard_persist = self.snapshot.has_onboard_profiles
            && lxhub_hidpp::profiles::supports_write(self.profile_format);
        if onboard_persist
            && (self.active_read_only
                || self.active_sector.is_none()
                || self.active_profile.is_none())
        {
            self.prepare_writable_profile("DPI change")?;
        }
        let target = self.round_to_supported_dpi(dpi);
        let confirmed = self.set_sensor_dpi_verified(target)?;
        self.snapshot.current_dpi = confirmed;
        if onboard_persist
            && let Some(sector) = self.active_sector
            && let Some(profile) = self.active_profile.clone()
            && !profile.dpi_levels.is_empty()
        {
            let mut updated = profile;
            let active = usize::from(updated.active_dpi)
                .min(updated.dpi_levels.len().saturating_sub(1));
            for (index, level) in updated.dpi_levels.iter_mut().enumerate() {
                level.is_default = index == active;
                if index == active {
                    level.x = confirmed;
                    level.y = confirmed;
                }
            }
            updated.active_dpi = active as u8;
            let format = self.profile_format;
            let size = self.sector_size;
            self.hidpp()?
                .write_profile(format, sector, size, &updated)
                .map_err(|err| {
                    format!(
                        "failed to store DPI {confirmed} in onboard profile (format {format}, sector 0x{sector:04x}): {err}"
                    )
                })?;
            OnboardProfiles::set_current_dpi_index(self.hidpp()?.client_mut(), active as u8)
                .map_err(|err| format!("setting active DPI stage {active} failed: {err}"))?;
            self.active_profile = Some(updated.clone());
            self.snapshot.active_stage = active as u8;
            self.snapshot.dpi_stages = updated.dpi_levels;
        }
        Ok(confirmed)
    }

    pub fn set_active_stage(&mut self, index: u8) -> Result<(), String> {
        OnboardProfiles::set_current_dpi_index(self.hidpp()?.client_mut(), index)
            .map_err(|err| err.to_string())?;
        let level = self
            .active_profile
            .as_ref()
            .and_then(|profile| profile.dpi_levels.get(usize::from(index)).copied());
        self.snapshot.active_stage = index;
        if let Some(level) = level {
            let confirmed = if self.snapshot.has_dpi {
                self.set_sensor_dpi_verified(level.x)?
            } else {
                level.x
            };
            self.snapshot.current_dpi = confirmed;
        }
        Ok(())
    }

    pub fn edit_stage_dpi(&mut self, stage: u8, dpi: u16) -> Result<(), String> {
        self.prepare_writable_profile("DPI stage")?;
        let dpi = self.round_to_supported_dpi(dpi);
        let profile = self
            .active_profile
            .as_mut()
            .ok_or("no active profile is loaded")?;
        let level = profile
            .dpi_levels
            .get_mut(usize::from(stage))
            .ok_or("invalid DPI stage")?;
        level.x = dpi;
        level.y = dpi;
        let to_write = profile.clone();
        self.write_active_profile_and_reload(&to_write)?;
        let active = to_write
            .dpi_levels
            .iter()
            .position(|level| level.is_default)
            .unwrap_or_else(|| {
                usize::from(to_write.active_dpi).min(to_write.dpi_levels.len().saturating_sub(1))
            });
        let target_dpi = to_write
            .dpi_levels
            .get(active)
            .map(|level| level.x)
            .unwrap_or(dpi);
        let restore = (Some(target_dpi), Some(active as u8));
        self.active_profile = Some(to_write.clone());
        self.restore_runtime_dpi(&to_write, restore)?;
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
        let live_dpi = self.capture_live_dpi();
        self.prepare_writable_profile("button binding")?;
        if self.snapshot.has_onboard_profiles {
            let current = self.active_profile.clone();
            if let Some(profile) = current
                && self.snapshot.has_dpi
            {
                // A factory→user migration reloads the onboard profile and can
                // change the live sensor DPI; put the captured value back
                // before the binding is written.
                self.restore_runtime_dpi(&profile, live_dpi)?;
            }
        }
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
        self.apply_live_dpi_to_profile(&mut to_write, live_dpi);
        if let Err(err) = self.write_active_profile_and_reload(&to_write) {
            self.active_profile = original_profile;
            return Err(err);
        }
        self.active_profile = Some(to_write.clone());
        self.restore_runtime_dpi(&to_write, live_dpi)?;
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
                CidReportingChange {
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

    fn find_reprog_cid(&self, candidates: &[ControlId]) -> Option<ControlId> {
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
        self.ensure_writable("profile switch")?;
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
        self.snapshot.active_stage = profile.active_dpi;
        self.snapshot.dpi_stages = profile.dpi_levels.clone();
        self.snapshot.buttons = profile.buttons.clone();
        self.snapshot.gshift_buttons = profile.gshift_buttons.clone();
        self.snapshot.active_profile_name = profile_name(&profile, slot);
        if let Some(level) = profile.dpi_levels.get(usize::from(profile.active_dpi)) {
            self.snapshot.current_dpi = level.x;
        }
        // The device switches profiles on its own too; resync the live sensor
        // stage so the DPI readout does not drift from the active profile.
        let _ =
            OnboardProfiles::set_current_dpi_index(self.hidpp()?.client_mut(), profile.active_dpi);
        if let Some(level) = profile.dpi_levels.get(usize::from(profile.active_dpi))
            && self.snapshot.has_dpi
        {
            match self.set_sensor_dpi_verified(level.x) {
                Ok(confirmed) => self.snapshot.current_dpi = confirmed,
                Err(err) => return Err(err),
            }
        }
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
        if zone == 0x00 || zone == 0xFF {
            return Err(format!("per-key zone ID 0x{zone:02X} is reserved"));
        }
        self.hidpp()?
            .set_per_key_color(zone, r, g, b)
            .map_err(|err| err.to_string())?;
        Ok(())
    }

    pub fn set_keyboard_brightness(&mut self, brightness: u8) -> Result<(), String> {
        if !self.snapshot.capabilities.supports_rgb() {
            return Err("this keyboard has no lighting controller".into());
        }
        let clamped = brightness.min(100);
        let device = self.hidpp()?;
        if !device.has_backlight_control() {
            return Err("this keyboard has no adjustable backlight".into());
        }
        device
            .set_keyboard_brightness(clamped)
            .map_err(|err| err.to_string())?;
        self.snapshot.keyboard_brightness = clamped;
        Ok(())
    }
}

/// Control-ID candidates for the actions `0x1b04 setCidReporting` can remap
/// natively. Keyboard shortcuts and macros have no control ID and require an
/// onboard profile table instead.
fn action_to_reprog_cids(action: &ButtonAction) -> Vec<ControlId> {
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

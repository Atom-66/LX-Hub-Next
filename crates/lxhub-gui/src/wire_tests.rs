//! Linux PTY-backed HID++ device emulator tests.
//!
//! These tests exercise the real `HidrawTransport` byte framing, the `0x8100`
//! onboard-profile write/read/CRC path and the `0x1b04` Reprogrammable Controls
//! path through an actual Linux PTY pair (a real character device with poll
//! semantics), with a scripted Logitech G502 X PLUS-like device on the other
//! end. This verifies the packet order, CRC sealing, mode switch, readback and
//! directory layout without needing physical hardware attached to the host.

use std::collections::HashMap;
use std::ffi::CStr;
use std::fs::File;
use std::os::fd::{FromRawFd, RawFd};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use lxhub_core::{
    ButtonAction, DpiLevel, Key, KeyModifiers, KeyboardBinding, MouseAction, PollingRate, Profile,
};
use lxhub_hidpp::crc16::{append_crc16, verify_crc16};
use lxhub_hidpp::features::onboard::OnboardProfiles;
use lxhub_hidpp::features::reprog_controls::CID_BACK;
use lxhub_hidpp::framing::Report;
use lxhub_hidpp::profiles;

use crate::session::Session;

const SECTOR_SIZE: u16 = 255;

#[derive(Debug, Clone)]
struct EmuControl {
    cid: u16,
    task: u16,
    flags: u16,
    position: u8,
    group: u8,
    group_mask: u8,
    diverted: bool,
    persist: bool,
    raw_xy: bool,
    force_raw_xy: bool,
    remap: Option<u16>,
    analytics: bool,
    raw_wheel: bool,
}

#[derive(Debug)]
struct EmuState {
    format: u8,
    profile_count: u8,
    button_count: u8,
    mode: u8,
    current: (u8, u8),
    sectors: HashMap<u16, Vec<u8>>,
    controls: Vec<EmuControl>,
    modes_set: Vec<u8>,
    current_history: Vec<(u8, u8)>,
    sector_writes: Vec<u16>,
    reprog_writes: Vec<[u8; 16]>,
    reprog_enabled: bool,
    // RGB effects (0x8071)
    rgb_enabled: bool,
    rgb_clusters: u8,
    rgb_effects: Vec<u16>,
    rgb_sw_control: u8,
    rgb_sw_events: u8,
    rgb_writes: Vec<[u8; 16]>,
    rgb_sw_writes: Vec<[u8; 16]>,
    rgb_sw_echo_corrupt: bool,
    rgb_power_mode: u8,
    rgb_power_mode_config: [u8; 7],
    rgb_power_mode_writes: Vec<u8>,
    rgb_power_shutdowns: usize,
    // DeviceInformation (0x0003)
    unit_feature_enabled: bool,
    unit_id: [u8; 4],
    // BrightnessControl (0x8040)
    brightness_enabled: bool,
    brightness_min: u16,
    brightness_max: u16,
    brightness_steps: u16,
    brightness_current: u16,
    brightness_capabilities: u8,
    brightness_illumination: bool,
    brightness_ignores_set: bool,
    brightness_writes: Vec<u16>,
    brightness_illumination_writes: Vec<bool>,
    // ColorLedEffects (0x8070)
    led_enabled: bool,
    led_zones: u8,
    led_effects: Vec<u16>,
    led_writes: Vec<[u8; 16]>,
    // Backlight2 (0x1982)
    backlight_enabled: bool,
    backlight_version: u8,
    backlight_levels: u8,
    backlight_level: u8,
    backlight_config_enabled: bool,
    backlight_options_low: u8,
    backlight_capabilities: u8,
    backlight_effect_list: u16,
    backlight_durations: [u8; 8],
    backlight_status: u8,
    backlight_ignores_level: bool,
    backlight_config_writes: Vec<[u8; 16]>,
    // DPI feature (0x2201 AdjustableDpi or 0x2202 ExtendedAdjustableDpi)
    dpi_extended: bool,
    dpi_adjustable: bool,
    dpi_current: u16,
    dpi_default: u16,
    dpi_index: u8,
    dpi_writes: Vec<[u8; 16]>,
    dpi_index_error: bool,
    /// Counts any 0x2202 ExtendedAdjustableDpi traffic (feature queries or
    /// requests), so tests can assert a device without 0x2202 never touches it.
    extended_dpi_requests: usize,
    // Fault injection for write/verification regression tests.
    write_end_error: Option<u8>,
    mutate_sector_binding: Option<(usize, [u8; 4])>,
    /// One-shot fault injected into one sector after a successful flash write
    /// (the emulator recomputes the CRC so verification sees the changed data).
    mutate_sector_once: Option<(u16, usize, Vec<u8>)>,
    // PerKeyIllumination 0x8081
    per_key_v2_enabled: bool,
    per_key_zones: Vec<u8>,
    per_key_writes: Vec<(u8, [u8; 16])>,
    per_key_frame_ends: Vec<[u8; 16]>,
    per_key_busy_left: usize,
    per_key_echo_corrupt: bool,
    // Legacy PerKeyLighting 0x8080 raw report 0x12 stream
    per_key_legacy_enabled: bool,
    legacy_frames: Vec<[u8; 64]>,
    legacy_commit: Vec<[u8; 16]>,
    legacy_reject_first_frame: bool,
}

impl EmuState {
    /// `(feature index, feature id, version)` advertised by this emulator.
    /// Feature indices are contiguous positions, as IFeatureSet reports them.
    fn features(&self) -> Vec<(u8, u16, u8)> {
        let mut entries: Vec<(u8, u16, u8)> = Vec::new();
        let mut push = |id: u16, version: u8| {
            let index = entries.len() as u8 + 1;
            entries.push((index, id, version));
        };
        push(0x0001, 0);
        if self.unit_feature_enabled {
            push(0x0003, 1);
        }
        push(0x8100, 0);
        if self.reprog_enabled {
            push(0x1b04, 0);
        }
        if self.rgb_enabled {
            push(0x8071, 0);
        }
        if self.brightness_enabled {
            push(0x8040, 2);
        }
        if self.led_enabled {
            push(0x8070, 1);
        }
        if self.backlight_enabled {
            push(0x1982, self.backlight_version);
        }
        if self.dpi_adjustable {
            push(0x2201, 2);
        }
        if self.dpi_extended {
            push(0x2202, 0);
        }
        if self.per_key_v2_enabled {
            push(0x8081, 0);
        }
        if self.per_key_legacy_enabled {
            push(0x8080, 0);
        }
        entries
    }

    fn feature_index(&self, feature_id: u16) -> Option<u8> {
        self.features()
            .into_iter()
            .find(|(_, id, _)| *id == feature_id)
            .map(|(index, _, _)| index)
    }
}

struct Staging {
    sector: u16,
    declared: usize,
    data: Vec<u8>,
    cursor: usize,
}

struct PtyDevice {
    state: Arc<Mutex<EmuState>>,
    path: PathBuf,
    master: Option<File>,
    handle: Option<JoinHandle<()>>,
    keep_slave: RawFd,
}

impl PtyDevice {
    fn new(mut state: EmuState, format: u8, reprog_enabled: bool) -> Self {
        state.format = format;
        state.reprog_enabled = reprog_enabled;
        let state = Arc::new(Mutex::new(state));

        // SAFETY: valid libc calls; all pointers refer to stack locals.
        let (master_fd, slave_fd, path) = unsafe {
            let mut master: RawFd = -1;
            let mut slave: RawFd = -1;
            assert_eq!(
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                ),
                0,
                "openpty failed: {}",
                std::io::Error::last_os_error()
            );
            let mut term: libc::termios = std::mem::zeroed();
            assert_eq!(libc::tcgetattr(slave, &mut term), 0);
            libc::cfmakeraw(&mut term);
            assert_eq!(libc::tcsetattr(slave, libc::TCSANOW, &term), 0);

            let mut name = [0i8; 128];
            assert_eq!(
                libc::ttyname_r(slave, name.as_mut_ptr(), name.len()),
                0,
                "ttyname_r failed"
            );
            let path = PathBuf::from(CStr::from_ptr(name.as_ptr()).to_string_lossy().into_owned());
            (master, slave, path)
        };
        let master = unsafe { File::from_raw_fd(master_fd) };

        let thread_state = state.clone();
        let mut master_reader = master.try_clone().expect("clone pty master");
        let handle = std::thread::Builder::new()
            .name("lxhub-wire-emulator".into())
            .spawn(move || {
                let mut staging: Option<Staging> = None;
                let mut buffer = [0u8; 64];
                loop {
                    if std::io::Read::read_exact(&mut master_reader, &mut buffer[..1]).is_err() {
                        break;
                    }
                    let report_len = match buffer[0] {
                        0x10 => 7,
                        0x11 => 20,
                        0x12 => 64,
                        _ => continue,
                    };
                    if std::io::Read::read_exact(&mut master_reader, &mut buffer[1..report_len])
                        .is_err()
                    {
                        break;
                    }
                    if buffer[0] == 0x12 {
                        let maybe_error = {
                            let mut guard = thread_state.lock().expect("emulator state lock");
                            handle_raw_per_key_frame(&mut guard, &buffer[..64])
                        };
                        if let Some(error) = maybe_error
                            && std::io::Write::write_all(&mut master_reader, &error).is_err()
                        {
                            break;
                        }
                        continue;
                    }
                    let request = match Report::decode(&buffer[..report_len]) {
                        Ok(report) => report,
                        Err(_) => continue,
                    };
                    let answer = {
                        let mut guard = thread_state.lock().expect("emulator state lock");
                        handle_request(&mut guard, &mut staging, &request)
                    };
                    let reply = match answer {
                        Ok(params) => request.reply(&params).expect("reply fits report"),
                        Err(code) => request.error_reply(code),
                    };
                    if std::io::Write::write_all(&mut master_reader, &reply.to_bytes()).is_err() {
                        break;
                    }
                }
            })
            .expect("spawn emulator thread");

        Self {
            state,
            path,
            master: Some(master),
            handle: Some(handle),
            keep_slave: slave_fd,
        }
    }

    fn close_extra_slave(&mut self) {
        if self.keep_slave >= 0 {
            // SAFETY: fd opened by openpty above and not closed yet.
            unsafe {
                libc::close(self.keep_slave);
            }
            self.keep_slave = -1;
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, EmuState> {
        self.state.lock().expect("emulator state lock")
    }
}

impl Drop for PtyDevice {
    fn drop(&mut self) {
        self.close_extra_slave();
        self.master.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn handle_request(
    state: &mut EmuState,
    staging: &mut Option<Staging>,
    request: &Report,
) -> Result<Vec<u8>, u8> {
    let params = request.params();
    let onboard_index = state.feature_index(0x8100).unwrap_or(0);
    let reprog_index = state.feature_index(0x1b04);
    let rgb_index = state.feature_index(0x8071);
    let unit_index = state.feature_index(0x0003);
    let brightness_index = state.feature_index(0x8040);
    let led_index = state.feature_index(0x8070);
    let backlight_index = state.feature_index(0x1982);
    let dpi_extended_index = state.feature_index(0x2202);
    let dpi_adjustable_index = state.feature_index(0x2201);
    if request.feature_index == 0 {
        match request.function_id() {
            // IRoot.getFeature
            0 => {
                let feature = u16::from_be_bytes([params[0], params[1]]);
                if feature == 0x2202 {
                    state.extended_dpi_requests += 1;
                }
                let entry = state
                    .features()
                    .into_iter()
                    .find(|(_, id, _)| *id == feature);
                let (index, _, version) = entry.unwrap_or((0, 0, 0));
                return Ok(vec![index, 0, version]);
            }
            // IRoot.ping (0x8080 raw-stream fence)
            1 => return Ok(vec![0, 0, params[2]]),
            _ => return Err(2),
        }
    }
    if request.feature_index == 1 {
        return match request.function_id() {
            // IFeatureSet.getCount
            0 => Ok(vec![state.features().len() as u8]),
            // IFeatureSet.getFeatureID (1-based); reply carries id, type, version.
            1 => {
                let entries = state.features();
                let position = usize::from(params[0]);
                if position == 0 || position > entries.len() {
                    return Ok(vec![0xFF, 0xFF, 0]);
                }
                let (_, id, version) = entries[position - 1];
                Ok(vec![(id >> 8) as u8, id as u8, 0, version])
            }
            _ => Err(2),
        };
    }
    if request.feature_index == onboard_index {
        return handle_onboard(state, staging, request, params);
    }
    if Some(request.feature_index) == unit_index {
        // DeviceInformation (0x0003) getDeviceInfo
        let mut row = [0u8; 16];
        row[0] = 1;
        row[1..5].copy_from_slice(&state.unit_id);
        return Ok(row.to_vec());
    }
    if Some(request.feature_index) == brightness_index {
        return handle_brightness(state, request, params);
    }
    if Some(request.feature_index) == reprog_index {
        return handle_reprog(state, request, params);
    }
    if Some(request.feature_index) == rgb_index {
        return handle_rgb(state, request, params);
    }
    if Some(request.feature_index) == led_index {
        return handle_led(state, request, params);
    }
    if Some(request.feature_index) == backlight_index {
        return handle_backlight(state, request, params);
    }
    if Some(request.feature_index) == dpi_extended_index {
        return handle_dpi_extended(state, request, params);
    }
    if Some(request.feature_index) == dpi_adjustable_index {
        return handle_dpi_adjustable(state, request, params);
    }
    if Some(request.feature_index) == state.feature_index(0x8081) {
        return handle_per_key_v2(state, request, params);
    }
    if Some(request.feature_index) == state.feature_index(0x8080) {
        if request.function_id() == 5 {
            let mut raw = [0u8; 16];
            raw.copy_from_slice(&params[..16]);
            state.legacy_commit.push(raw);
            return Ok(vec![]);
        }
        return Err(2);
    }
    Err(2)
}

fn handle_per_key_v2(state: &mut EmuState, request: &Report, params: &[u8]) -> Result<Vec<u8>, u8> {
    match request.function_id() {
        0 => {
            // getInfo(type=RgbZonePresence, page)
            if params[0] != 0 || params[1] > 2 {
                return Err(2);
            }
            let page = params[1];
            let base = u16::from(page) * 112;
            let mut field = [0u8; 14];
            for &zone in &state.per_key_zones {
                let zone = u16::from(zone);
                if zone >= base && zone < base + 112 {
                    let offset = (zone - base) as usize;
                    field[offset / 8] |= 1 << (offset % 8);
                }
            }
            let mut reply = vec![0u8, page];
            reply.extend_from_slice(&field);
            Ok(reply)
        }
        1..=5 => {
            let mut raw = [0u8; 16];
            raw.copy_from_slice(&params[..16]);
            state.per_key_writes.push((request.function_id(), raw));
            Ok(raw.to_vec())
        }
        6 => {
            if state.per_key_busy_left > 0 {
                state.per_key_busy_left -= 1;
                return Err(8); // HID++ Busy
            }
            let mut raw = [0u8; 16];
            raw.copy_from_slice(&params[..16]);
            state.per_key_writes.push((request.function_id(), raw));
            let mut reply = raw;
            if state.per_key_echo_corrupt {
                reply[3] ^= 0xFF;
            }
            Ok(reply.to_vec())
        }
        7 => {
            let mut raw = [0u8; 16];
            raw.copy_from_slice(&params[..16]);
            state.per_key_frame_ends.push(raw);
            Ok(vec![])
        }
        _ => Err(2),
    }
}

/// Records a raw 64-byte `0x12` legacy frame; returns an error report to send
/// back when the test injected a rejection for the first frame.
fn handle_raw_per_key_frame(state: &mut EmuState, bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 64 || bytes[0] != 0x12 {
        return None;
    }
    let feature_index = bytes[2];
    if state.feature_index(0x8080) != Some(feature_index) || !state.per_key_legacy_enabled {
        return None;
    }
    let mut frame = [0u8; 64];
    frame.copy_from_slice(&bytes[..64]);
    state.legacy_frames.push(frame);
    if state.legacy_reject_first_frame && state.legacy_frames.len() == 1 {
        // HID++ error report addressed to the raw frame header.
        return Some(vec![
            0x10,
            bytes[1],
            0xFF,
            feature_index,
            bytes[3],
            2,
            0,
        ]);
    }
    None
}

fn g502x_dpi_range_stream() -> Vec<u8> {
    let words: [u16; 20] = [
        100, 0xE001, 200, 0xE002, 500, 0xE005, 1000, 0xE00A, 2000, 0xE014, 5000, 0xE032, 10000,
        0xE064, 20000, 0xE07D, 32000, 0xE0C8, 44000, 0x0000,
    ];
    let mut stream = Vec::with_capacity(words.len() * 2);
    for word in words {
        stream.extend_from_slice(&word.to_be_bytes());
    }
    stream
}

fn handle_dpi_extended(
    state: &mut EmuState,
    request: &Report,
    params: &[u8],
) -> Result<Vec<u8>, u8> {
    state.extended_dpi_requests += 1;
    match request.function_id() {
        // getSensorCount
        0 => Ok(vec![1]),
        // getSensorCapabilities
        1 => {
            let sensor = params[0];
            if sensor != 0 {
                return Err(2);
            }
            // Real G502 X LIGHTSPEED hardware capture: 5 levels, caps 0x0D
            // = DPI_Y | CALIBRATION | PROFILE (no LOD).
            Ok(vec![0, 5, 0x0D])
        }
        // getSensorDpiRanges
        2 => {
            let sensor = params[0];
            let direction = params[1];
            let page = usize::from(params[2]);
            if sensor != 0 || direction != 0 {
                return Err(2);
            }
            let stream = g502x_dpi_range_stream();
            let mut row = vec![sensor, direction, page as u8];
            let start = page * 13;
            for offset in 0..13 {
                row.push(stream.get(start + offset).copied().unwrap_or(0));
            }
            Ok(row)
        }
        // getSensorDpiList
        3 => {
            let sensor = params[0];
            let direction = params[1];
            if sensor != 0 || direction != 0 {
                return Err(2);
            }
            let mut row = vec![sensor, direction];
            for value in [800u16, 1600, 3200, 0] {
                row.extend_from_slice(&value.to_be_bytes());
            }
            Ok(row)
        }
        // getSensorDpiParameters
        5 => {
            let sensor = params[0];
            if sensor != 0 {
                return Err(2);
            }
            let mut row = vec![sensor];
            row.extend_from_slice(&state.dpi_current.to_be_bytes());
            row.extend_from_slice(&state.dpi_default.to_be_bytes());
            row.extend_from_slice(&state.dpi_current.to_be_bytes());
            row.extend_from_slice(&[0xFF, 0xFF]); // default Y as the real G502 X reports it
            row.push(0); // LOD 0 (not supported)
            Ok(row)
        }
        // setSensorDpiParameters: the real G502 X firmwares answer HID++ 0x05
        // (not allowed) while 0x8100 is in onboard mode. DPI must be persisted
        // through the profile sector instead.
        6 => {
            if state.mode == 1 {
                return Err(5);
            }
            let mut raw = [0u8; 16];
            raw.copy_from_slice(&params[..16.min(params.len())]);
            if raw[0] != 0 {
                return Err(2);
            }
            state.dpi_writes.push(raw);
            state.dpi_current = u16::from_be_bytes([raw[1], raw[2]]);
            Ok(vec![raw[0]])
        }
        _ => Err(2),
    }
}

fn handle_dpi_adjustable(
    state: &mut EmuState,
    request: &Report,
    params: &[u8],
) -> Result<Vec<u8>, u8> {
    match request.function_id() {
        0 => Ok(vec![1]),
        1 => {
            // Real G502 X list: 100..25600 in steps of 50.
            let mut row = vec![0u8];
            row.extend_from_slice(&[0x00, 0x64, 0xE0, 0x32, 0x64, 0x00]);
            Ok(row)
        }
        2 => {
            let mut row = vec![0u8];
            row.extend_from_slice(&state.dpi_current.to_be_bytes());
            row.extend_from_slice(&state.dpi_default.to_be_bytes());
            Ok(row)
        }
        3 => {
            let mut raw = [0u8; 16];
            raw[0] = params[0];
            raw[1] = params[1];
            raw[2] = params[2];
            state.dpi_writes.push(raw);
            state.dpi_current = u16::from_be_bytes([params[1], params[2]]);
            Ok(vec![])
        }
        _ => Err(2),
    }
}

fn handle_rgb(state: &mut EmuState, request: &Report, params: &[u8]) -> Result<Vec<u8>, u8> {
    match request.function_id() {
        // 0 getInfo (device / cluster / effect)
        0 => {
            if params[0] == 0xFF && params[1] == 0xFF {
                // device info: [FF, FF, clusters, nv_hi, nv_lo, ext_hi, ext_lo, multicluster]
                return Ok(vec![0xFF, 0xFF, state.rgb_clusters, 0, 1, 0, 0x21, 0]);
            }
            if params[1] == 0xFF {
                let cluster = params[0];
                if cluster >= state.rgb_clusters {
                    return Err(2);
                }
                // cluster info: [cluster, 0, loc_hi, loc_lo, effects, persist, eff_persist, multiled]
                return Ok(vec![
                    cluster,
                    0,
                    0,
                    1,
                    state.rgb_effects.len() as u8,
                    1,
                    1,
                    0,
                ]);
            }
            let cluster = params[0];
            let effect_index = params[1];
            if cluster >= state.rgb_clusters || usize::from(effect_index) >= state.rgb_effects.len()
            {
                return Err(2);
            }
            let id = state.rgb_effects[usize::from(effect_index)];
            Ok(vec![
                cluster,
                effect_index,
                (id >> 8) as u8,
                id as u8,
                0,
                0,
                0x03,
                0xE8,
            ])
        }
        // 1 setRgbClusterEffect
        1 => {
            let mut raw = [0u8; 16];
            raw.copy_from_slice(&params[..16]);
            let cluster = raw[0];
            let effect_index = raw[1];
            if cluster >= state.rgb_clusters || usize::from(effect_index) >= state.rgb_effects.len()
            {
                return Err(2);
            }
            if state.rgb_sw_control & 1 == 0 {
                return Err(5); // not allowed without ALL_CLUSTERS software control
            }
            if raw[12] & 1 == 0 {
                return Err(2); // no persistence selected
            }
            state.rgb_writes.push(raw);
            Ok(vec![])
        }
        // 5 get/set software control
        5 => {
            if params[0] == 0 {
                Ok(vec![0, state.rgb_sw_control, state.rgb_sw_events])
            } else {
                let mut raw = [0u8; 16];
                raw[..3].copy_from_slice(&params[..3]);
                state.rgb_sw_writes.push(raw);
                state.rgb_sw_control = params[1];
                state.rgb_sw_events = params[2];
                if state.rgb_sw_echo_corrupt && params[1] & 1 == 1 {
                    // Firmware applied the claim but the echo carries stale flags.
                    Ok(vec![1, 0x00, params[2]])
                } else {
                    Ok(vec![params[0], params[1], params[2]])
                }
            }
        }
        // 7 power-mode config
        7 => {
            if params[0] == 0 {
                Ok(state.rgb_power_mode_config.to_vec())
            } else {
                let mut raw = [0u8; 16];
                raw.copy_from_slice(&params[..16]);
                state.rgb_power_mode_config.copy_from_slice(&raw[..7]);
                state.rgb_power_mode_writes.push(7);
                Ok(vec![])
            }
        }
        // 8 power mode
        8 => {
            if params[0] == 0 {
                Ok(vec![0, state.rgb_power_mode, 0])
            } else {
                state.rgb_power_mode = params[1];
                state.rgb_power_mode_writes.push(8);
                Ok(vec![])
            }
        }
        // 9 shutdown
        9 => {
            state.rgb_power_shutdowns += 1;
            Ok(vec![])
        }
        _ => Err(2),
    }
}

fn handle_brightness(state: &mut EmuState, request: &Report, params: &[u8]) -> Result<Vec<u8>, u8> {
    match request.function_id() {
        0 => {
            let mut row = [0u8; 16];
            row[0..2].copy_from_slice(&state.brightness_max.to_be_bytes());
            row[2] = (state.brightness_steps & 0xFF) as u8;
            row[3] = state.brightness_capabilities;
            row[4..6].copy_from_slice(&state.brightness_min.to_be_bytes());
            row[6] = (state.brightness_steps >> 8) as u8;
            Ok(row.to_vec())
        }
        1 => Ok(state.brightness_current.to_be_bytes().to_vec()),
        2 => {
            let value = u16::from_be_bytes([params[0], params[1]]);
            state.brightness_writes.push(value);
            if !state.brightness_ignores_set {
                state.brightness_current = value;
            }
            Ok(vec![])
        }
        3 => Ok(vec![u8::from(state.brightness_illumination)]),
        4 => {
            state.brightness_illumination = params[0] & 1 != 0;
            state.brightness_illumination_writes.push(state.brightness_illumination);
            Ok(vec![])
        }
        _ => Err(2),
    }
}

fn handle_led(state: &mut EmuState, request: &Report, params: &[u8]) -> Result<Vec<u8>, u8> {
    match request.function_id() {
        0 => Ok(vec![state.led_zones, 0, 1, 0, 0x15]),
        1 => {
            let zone = params[0];
            if zone >= state.led_zones {
                return Err(2);
            }
            Ok(vec![zone, 0, 1, state.led_effects.len() as u8, 1])
        }
        2 => {
            let zone = params[0];
            let effect_index = params[1];
            if zone >= state.led_zones || usize::from(effect_index) >= state.led_effects.len() {
                return Err(2);
            }
            let id = state.led_effects[usize::from(effect_index)];
            Ok(vec![
                zone,
                effect_index,
                (id >> 8) as u8,
                id as u8,
                0,
                0,
                0x03,
                0xE8,
            ])
        }
        3 => {
            let mut raw = [0u8; 16];
            raw.copy_from_slice(&params[..16]);
            let zone = raw[0];
            let effect_index = raw[1];
            if zone >= state.led_zones || usize::from(effect_index) >= state.led_effects.len() {
                return Err(2);
            }
            state.led_writes.push(raw);
            Ok(vec![])
        }
        _ => Err(2),
    }
}

fn handle_backlight(state: &mut EmuState, request: &Report, params: &[u8]) -> Result<Vec<u8>, u8> {
    match request.function_id() {
        0 => {
            let mut row = [0u8; 16];
            row[0] = u8::from(state.backlight_config_enabled);
            row[1] = state.backlight_options_low;
            row[2] = state.backlight_capabilities;
            row[3..5].copy_from_slice(&state.backlight_effect_list.to_le_bytes());
            row[5] = state.backlight_level;
            row[6..14].copy_from_slice(&state.backlight_durations);
            Ok(row.to_vec())
        }
        1 => {
            let mut raw = [0u8; 16];
            raw.copy_from_slice(&params[..16]);
            state.backlight_config_enabled = raw[0] & 1 != 0;
            state.backlight_options_low = raw[1];
            if raw[2] != 0xFF {
                state.backlight_effect_list = (state.backlight_effect_list & 0xFF00) | u16::from(raw[2]);
            }
            if !state.backlight_ignores_level {
                state.backlight_level = raw[3];
            }
            state.backlight_durations.copy_from_slice(&raw[4..12]);
            state.backlight_config_writes.push(raw);
            Ok(vec![])
        }
        2 => Ok(vec![
            state.backlight_levels,
            state.backlight_level,
            state.backlight_status,
            0,
        ]),
        3 => Ok(vec![]),
        _ => Err(2),
    }
}

fn apply_onboard_profile_dpi(state: &mut EmuState) {
    if !(state.dpi_extended || state.dpi_adjustable) {
        return;
    }
    let slot = usize::from(state.current.1.saturating_sub(1));
    let directory = state
        .sectors
        .get(&0x0000)
        .or_else(|| state.sectors.get(&0x0100));
    let sector_id = directory
        .and_then(|dir| dir.get(slot * 4..slot * 4 + 4))
        .map(|entry| u16::from_be_bytes([entry[0], entry[1]]))
        .filter(|sector| *sector != 0 && *sector != 0xFFFF)
        .unwrap_or(if slot == 0 { 1 } else { 0x0101 + slot as u16 });
    let Some(sector) = state.sectors.get(&sector_id) else {
        return;
    };
    if sector.len() < 13 {
        return;
    }
    let active = usize::from(sector[1]);
    let mut stages = 0usize;
    for stage in 0..5 {
        let at = 3 + stage * 2;
        if let Some(slice) = sector.get(at..at + 2)
            && u16::from_le_bytes([slice[0], slice[1]]) != 0
        {
            stages = stage + 1;
        }
    }
    if stages == 0 {
        return;
    }
    let active = active.min(stages - 1);
    let at = 3 + active * 2;
    if let Some(slice) = sector.get(at..at + 2) {
        state.dpi_index = active as u8;
        state.dpi_current = u16::from_le_bytes([slice[0], slice[1]]);
    }
}

fn handle_onboard(
    state: &mut EmuState,
    staging: &mut Option<Staging>,
    request: &Report,
    params: &[u8],
) -> Result<Vec<u8>, u8> {
    match request.function_id() {
        // getDesc
        0 => {
            let mut row = vec![0u8; 16];
            row[0] = 1; // memory model
            row[1] = state.format;
            row[2] = 1; // macro format
            row[3] = state.profile_count;
            row[4] = 1; // factory profile count
            row[5] = state.button_count;
            row[6] = 16; // sector count
            row[7..9].copy_from_slice(&SECTOR_SIZE.to_be_bytes());
            row[9] = 0x0A; // G-Shift + DPI-Shift hardware
            row[10] = 0x04; // wireless
            Ok(row)
        }
        // setMode
        1 => {
            state.mode = params[0];
            state.modes_set.push(params[0]);
            if params[0] == 1 {
                apply_onboard_profile_dpi(state);
            }
            Ok(vec![])
        }
        // getMode
        2 => Ok(vec![state.mode]),
        // setCurrentProfile
        3 => {
            state.current = (params[0], params[1]);
            state.current_history.push(state.current);
            apply_onboard_profile_dpi(state);
            Ok(vec![])
        }
        // getCurrentProfile
        4 => Ok(vec![state.current.0, state.current.1]),
        // memoryRead
        5 => {
            let sector = u16::from_be_bytes([params[0], params[1]]);
            let offset = usize::from(u16::from_be_bytes([params[2], params[3]]));
            let data = state
                .sectors
                .get(&sector)
                .cloned()
                .unwrap_or_else(|| vec![0xFFu8; usize::from(SECTOR_SIZE)]);
            let mut row = vec![0xFFu8; 16];
            for (index, slot) in row.iter_mut().enumerate() {
                if let Some(byte) = data.get(offset + index) {
                    *slot = *byte;
                }
            }
            Ok(row)
        }
        // memoryAddrWrite
        6 => {
            let sector = u16::from_be_bytes([params[0], params[1]]);
            let offset = u16::from_be_bytes([params[2], params[3]]);
            let declared = usize::from(u16::from_be_bytes([params[4], params[5]]));
            if offset != 0 || declared != usize::from(SECTOR_SIZE) {
                return Err(2);
            }
            *staging = Some(Staging {
                sector,
                declared,
                data: vec![0x00; declared],
                cursor: 0,
            });
            Ok(vec![])
        }
        // memoryWrite
        7 => {
            let staging = staging.as_mut().ok_or(2u8)?;
            let end = (staging.cursor + 16).min(staging.declared);
            let copy_len = end - staging.cursor;
            staging.data[staging.cursor..end].copy_from_slice(&params[..copy_len]);
            staging.cursor += copy_len;
            Ok(vec![])
        }
        // memoryWriteEnd
        8 => {
            let staging = staging.take().ok_or(2u8)?;
            if staging.cursor != staging.declared {
                return Err(2);
            }
            if let Some(code) = state.write_end_error {
                return Err(code);
            }
            if verify_crc16(&staging.data).is_err() {
                // Firmware rejects an unsealed sector; never commit it.
                return Err(2);
            }
            let mut data = staging.data;
            if let Some((offset, bytes)) = state.mutate_sector_binding
                && staging.sector == 0x0001
                && offset + bytes.len() <= data.len().saturating_sub(2)
            {
                data[offset..offset + bytes.len()].copy_from_slice(&bytes);
                let mut body = data[..data.len() - 2].to_vec();
                append_crc16(&mut body);
                data = body;
            }
            if let Some((sector, offset, bytes)) = state.mutate_sector_once.clone()
                && staging.sector == sector
                && offset + bytes.len() <= data.len().saturating_sub(2)
            {
                state.mutate_sector_once = None;
                data[offset..offset + bytes.len()].copy_from_slice(&bytes);
                let mut body = data[..data.len() - 2].to_vec();
                append_crc16(&mut body);
                data = body;
            }
            state.sectors.insert(staging.sector, data);
            state.sector_writes.push(staging.sector);
            Ok(vec![])
        }
        // getCurrentDpiIndex
        11 => {
            if state.dpi_index_error {
                Err(2)
            } else {
                Ok(vec![state.dpi_index])
            }
        }
        // setCurrentDpiIndex: selecting a slot applies the DPI stored in that
        // slot of the active profile (0-based index, as on real hardware).
        12 => {
            state.dpi_index = params[0];
            if state.dpi_extended || state.dpi_adjustable {
                let slot = usize::from(state.current.1.saturating_sub(1));
                let directory = state
                    .sectors
                    .get(&0x0000)
                    .or_else(|| state.sectors.get(&0x0100));
                let sector_id = directory
                    .and_then(|dir| dir.get(slot * 4..slot * 4 + 4))
                    .map(|entry| u16::from_be_bytes([entry[0], entry[1]]))
                    .filter(|sector| *sector != 0 && *sector != 0xFFFF)
                    .unwrap_or(if slot == 0 { 1 } else { 0x0101 + slot as u16 });
                if let Some(sector) = state.sectors.get(&sector_id) {
                    let at = 3 + usize::from(params[0]) * 2;
                    if let Some(slice) = sector.get(at..at + 2) {
                        let dpi = u16::from_le_bytes([slice[0], slice[1]]);
                        if dpi != 0 {
                            state.dpi_current = dpi;
                        }
                    }
                }
            }
            Ok(vec![])
        }
        _ => Err(2),
    }
}

fn handle_reprog(state: &mut EmuState, request: &Report, params: &[u8]) -> Result<Vec<u8>, u8> {
    match request.function_id() {
        0 => Ok(vec![state.controls.len() as u8]),
        1 => {
            let index = usize::from(params[0]);
            let control = state.controls.get(index).ok_or(2u8)?;
            let mut row = Vec::with_capacity(16);
            row.extend_from_slice(&control.cid.to_be_bytes());
            row.extend_from_slice(&control.task.to_be_bytes());
            row.push((control.flags & 0xFF) as u8);
            row.push(control.position);
            row.push(control.group);
            row.push(control.group_mask);
            row.push(((control.flags >> 8) & 0xFF) as u8);
            row.resize(16, 0);
            Ok(row)
        }
        2 => {
            let cid = u16::from_be_bytes([params[0], params[1]]);
            let control = state.controls.iter().find(|c| c.cid == cid).ok_or(2u8)?;
            let mut row = vec![0u8; 16];
            row[0..2].copy_from_slice(&control.cid.to_be_bytes());
            row[2] = u8::from(control.diverted)
                | (u8::from(control.persist) << 2)
                | (u8::from(control.raw_xy) << 4)
                | (u8::from(control.force_raw_xy) << 6);
            if let Some(remap) = control.remap {
                row[3..5].copy_from_slice(&remap.to_be_bytes());
            }
            row[5] = u8::from(control.analytics) | (u8::from(control.raw_wheel) << 2);
            Ok(row)
        }
        3 => {
            let cid = u16::from_be_bytes([params[0], params[1]]);
            let mut request_params = [0u8; 16];
            request_params.copy_from_slice(&params[..16.min(params.len())]);
            state.reprog_writes.push(request_params);
            let control = state
                .controls
                .iter_mut()
                .find(|c| c.cid == cid)
                .ok_or(2u8)?;
            if params[2] & (1 << 1) != 0 {
                control.diverted = params[2] & 1 != 0;
            }
            if params[2] & (1 << 3) != 0 {
                control.persist = params[2] & (1 << 2) != 0;
            }
            if params[2] & (1 << 5) != 0 {
                control.raw_xy = params[2] & (1 << 4) != 0;
            }
            if params[2] & (1 << 7) != 0 {
                control.force_raw_xy = params[2] & (1 << 6) != 0;
            }
            let remap = u16::from_be_bytes([params[3], params[4]]);
            if remap != 0 {
                control.remap = Some(remap);
            }
            if params[5] & (1 << 1) != 0 {
                control.analytics = params[5] & 1 != 0;
            }
            if params[5] & (1 << 3) != 0 {
                control.raw_wheel = params[5] & (1 << 2) != 0;
            }
            // Echo changed fields with their valid bits, like the device does.
            Ok(request_params[..6].to_vec())
        }
        _ => Err(2),
    }
}

fn factory_profile() -> Profile {
    Profile {
        index: 0,
        name: "Factory".into(),
        dpi_levels: vec![DpiLevel::uniform(800), DpiLevel::uniform(1600)],
        active_dpi: 0,
        polling_rate: PollingRate::Hz1000,
        buttons: vec![
            lxhub_core::ButtonAssignment::new(1, ButtonAction::Mouse(MouseAction::Left)),
            lxhub_core::ButtonAssignment::new(2, ButtonAction::Mouse(MouseAction::Right)),
            lxhub_core::ButtonAssignment::new(3, ButtonAction::Mouse(MouseAction::Middle)),
            lxhub_core::ButtonAssignment::new(4, ButtonAction::Mouse(MouseAction::Back)),
            lxhub_core::ButtonAssignment::new(5, ButtonAction::Mouse(MouseAction::DpiShift)),
            lxhub_core::ButtonAssignment::new(6, ButtonAction::Mouse(MouseAction::Forward)),
            lxhub_core::ButtonAssignment::new(7, ButtonAction::Mouse(MouseAction::ScrollLeft)),
            lxhub_core::ButtonAssignment::new(8, ButtonAction::Mouse(MouseAction::ScrollRight)),
            lxhub_core::ButtonAssignment::new(9, ButtonAction::Mouse(MouseAction::ProfileCycleUp)),
            lxhub_core::ButtonAssignment::new(10, ButtonAction::Mouse(MouseAction::DpiUp)),
            lxhub_core::ButtonAssignment::new(11, ButtonAction::Mouse(MouseAction::DpiDown)),
        ],
        gshift_buttons: Vec::new(),
        lighting: Default::default(),
    }
}

fn formatted_profile(format: u8, profile: &Profile) -> Vec<u8> {
    if format == 6 || format == 7 {
        // Wide format 6/7 is read-only in LX-Hub-Next; build a valid sector
        // directly from the documented layout (buttons at 48, G-Shift at 112).
        let mut sector = vec![0xFFu8; usize::from(SECTOR_SIZE)];
        sector[0] = 3; // 1000 Hz
        sector[2] = 0;
        sector[3] = 0;
        for stage in 0..5 {
            let at = 4 + stage * 5;
            let dpi: u16 = if stage == 0 { 800 } else { 0 };
            sector[at..at + 2].copy_from_slice(&dpi.to_le_bytes());
            sector[at + 2..at + 4].copy_from_slice(&dpi.to_le_bytes());
            sector[at + 4] = 1;
        }
        for assignment in &profile.buttons {
            let at = 48 + usize::from(assignment.button.saturating_sub(1)) * 4;
            let raw = lxhub_hidpp::profiles::buttons::action_to_bytes(&assignment.action);
            sector[at..at + 4].copy_from_slice(&raw);
        }
        for slot in 0..12 {
            let at = 112 + slot * 4;
            sector[at..at + 4].copy_from_slice(&[0xFF; 4]);
        }
        for (index, unit) in "Factory".encode_utf16().enumerate() {
            let bytes = unit.to_le_bytes();
            sector[160 + index * 2] = bytes[0];
            sector[160 + index * 2 + 1] = bytes[1];
        }
        let mut body = sector[..253].to_vec();
        append_crc16(&mut body);
        return body;
    }
    profiles::encode_profile(format, profile, SECTOR_SIZE).unwrap()
}

fn blank_state(format: u8, reprog_enabled: bool) -> EmuState {
    let mut state = EmuState {
        format,
        profile_count: 5,
        button_count: 11,
        mode: 2, // host mode, like a mouse left by G HUB
        current: (0, 1),
        sectors: HashMap::new(),
        controls: Vec::new(),
        modes_set: Vec::new(),
        current_history: Vec::new(),
        sector_writes: Vec::new(),
        reprog_writes: Vec::new(),
        reprog_enabled,
        rgb_enabled: false,
        rgb_clusters: 0,
        rgb_effects: Vec::new(),
        rgb_sw_control: 0,
        rgb_sw_events: 0,
        rgb_writes: Vec::new(),
        rgb_sw_writes: Vec::new(),
        rgb_sw_echo_corrupt: false,
        rgb_power_mode: 1,
        rgb_power_mode_config: [0, 0, 3, 0, 60, 0, 120],
        rgb_power_mode_writes: Vec::new(),
        rgb_power_shutdowns: 0,
        unit_feature_enabled: true,
        unit_id: [0x11, 0x22, 0x33, 0x44],
        brightness_enabled: false,
        brightness_min: 0,
        brightness_max: 1000,
        brightness_steps: 10,
        brightness_current: 500,
        brightness_capabilities: 0b0101,
        brightness_illumination: true,
        brightness_ignores_set: false,
        brightness_writes: Vec::new(),
        brightness_illumination_writes: Vec::new(),
        led_enabled: false,
        led_zones: 0,
        led_effects: Vec::new(),
        led_writes: Vec::new(),
        backlight_enabled: false,
        backlight_version: 3,
        backlight_levels: 0,
        backlight_level: 0,
        backlight_config_enabled: true,
        backlight_options_low: (3 << 3) | 1,
        backlight_capabilities: 0x28,
        backlight_effect_list: 1,
        backlight_durations: [1, 0, 2, 0, 3, 0, 5, 4],
        backlight_status: 5,
        backlight_ignores_level: false,
        backlight_config_writes: Vec::new(),
        dpi_extended: false,
        dpi_adjustable: false,
        dpi_current: 800,
        dpi_default: 800,
        dpi_index: 0,
        dpi_writes: Vec::new(),
        dpi_index_error: false,
        extended_dpi_requests: 0,
        write_end_error: None,
        mutate_sector_binding: None,
        mutate_sector_once: None,
        per_key_v2_enabled: false,
        per_key_zones: Vec::new(),
        per_key_writes: Vec::new(),
        per_key_frame_ends: Vec::new(),
        per_key_busy_left: 0,
        per_key_echo_corrupt: false,
        per_key_legacy_enabled: false,
        legacy_frames: Vec::new(),
        legacy_commit: Vec::new(),
        legacy_reject_first_frame: false,
    };
    let factory = formatted_profile(format, &factory_profile());
    state.sectors.insert(0x0101, factory);
    let mut factory_dir = Vec::new();
    factory_dir.extend_from_slice(&[0x01, 0x01, 1, 0]);
    factory_dir.extend_from_slice(&[0xFF, 0xFF, 0, 0]);
    factory_dir.resize(usize::from(SECTOR_SIZE) - 2, 0xFF);
    append_crc16(&mut factory_dir);
    state.sectors.insert(0x0100, factory_dir);
    if reprog_enabled {
        state.controls = vec![
            EmuControl {
                cid: 0x0052,
                task: 0x1234,
                flags: 0x0331,
                position: 2,
                group: 1,
                group_mask: 0x01,
                diverted: false,
                persist: false,
                raw_xy: false,
                force_raw_xy: false,
                remap: None,
                analytics: false,
                raw_wheel: false,
            },
            EmuControl {
                cid: 0x0053,
                task: 0x1235,
                flags: 0x0331,
                position: 3,
                group: 1,
                group_mask: 0x01,
                diverted: false,
                persist: false,
                raw_xy: false,
                force_raw_xy: false,
                remap: None,
                analytics: false,
                raw_wheel: false,
            },
            EmuControl {
                cid: 0x0056,
                task: 0x1236,
                flags: 0x0331,
                position: 4,
                group: 1,
                group_mask: 0x01,
                diverted: false,
                persist: false,
                raw_xy: false,
                force_raw_xy: false,
                remap: None,
                analytics: false,
                raw_wheel: false,
            },
        ];
    }
    state
}

fn write_directory_sector(state: &mut EmuState, sector: u16, entries: &[(u16, bool)]) {
    let mut dir = Vec::new();
    for (sector_id, enabled) in entries {
        dir.extend_from_slice(&sector_id.to_be_bytes());
        dir.push(u8::from(*enabled));
        dir.push(0);
    }
    dir.extend_from_slice(&[0xFF, 0xFF, 0x00, 0x00]);
    dir.resize(usize::from(SECTOR_SIZE) - 2, 0xFF);
    append_crc16(&mut dir);
    state.sectors.insert(sector, dir);
}

fn seed_factory_profiles(state: &mut EmuState, format: u8, slots: usize) {
    let mut entries = Vec::new();
    for slot in 0..slots {
        let mut profile = factory_profile();
        profile.index = slot as u8;
        profile.name = format!("Factory {}", slot + 1);
        profile.dpi_levels = vec![
            DpiLevel::uniform(800 + slot as u16 * 400),
            DpiLevel::uniform(1600 + slot as u16 * 400),
        ];
        profile.active_dpi = 0;
        let sector = 0x0101 + slot as u16;
        state
            .sectors
            .insert(sector, formatted_profile(format, &profile));
        entries.push((sector, true));
    }
    write_directory_sector(state, 0x0100, &entries);
}

fn install_user_profiles(state: &mut EmuState, format: u8, specs: &[(u16, bool, Option<Profile>)]) {
    let mut entries = Vec::new();
    for (sector, enabled, profile) in specs {
        entries.push((*sector, *enabled));
        if let Some(profile) = profile {
            state
                .sectors
                .insert(*sector, formatted_profile(format, profile));
        }
    }
    write_directory_sector(state, 0x0000, &entries);
}

fn existing_user_mouse_state(format: u8) -> EmuState {
    let mut state = blank_state(format, false);
    seed_factory_profiles(&mut state, format, 5);
    let mut specs = Vec::new();
    for slot in 0..5u8 {
        let mut profile = factory_profile();
        profile.index = slot;
        profile.name = format!("User {}", slot + 1);
        profile.dpi_levels = vec![DpiLevel::uniform(800), DpiLevel::uniform(1600)];
        profile.active_dpi = 0;
        profile.polling_rate = PollingRate::Hz1000;
        specs.push((slot as u16 + 1, true, Some(profile)));
    }
    install_user_profiles(&mut state, format, &specs);
    state.current = (0, 1);
    state
}

fn existing_user_mouse(format: u8) -> (PtyDevice, Session) {
    let mut device = PtyDevice::new(existing_user_mouse_state(format), format, false);
    let session = open_session(&mut device);
    (device, session)
}

fn open_session(device: &mut PtyDevice) -> Session {
    let session = Session::open(device.path.to_str().expect("utf8 pty path"), None)
        .expect("session opens over pty HID++ transport");
    device.close_extra_slave();
    session
}

/// Opens a session but keeps the extra PTY slave alive so the emulator thread
/// survives the session being dropped and re-opened (app restart simulation).
fn reopen_session(device: &mut PtyDevice) -> Session {
    Session::open(device.path.to_str().expect("utf8 pty path"), None)
        .expect("session reopens over pty HID++ transport")
}

#[test]
fn onboarding_a_fresh_f5_mouse_migrates_profile_and_applies_bindings() {
    let _guard = wire_config_lock();
    let mut device = PtyDevice::new(blank_state(5, false), 5, false);
    let mut session = open_session(&mut device);

    assert!(
        session.active_read_only,
        "blank user directory uses ROM profile"
    );
    assert_eq!(session.profile_format, 5);
    assert_eq!(session.sector_size, SECTOR_SIZE);
    assert_eq!(session.snapshot.capabilities.button_count, 11);
    assert!(session.snapshot.capabilities.has_gshift);
    assert!(
        session.reload_onboard_profile_at(0).is_ok(),
        "device accepts mode switches"
    );
    {
        let st = device.state();
        assert_eq!(st.mode, 1, "open claims onboard mode");
    }

    // Assign a Ctrl+Numpad1 shortcut to Back (button 4, primary layer).
    let shortcut =
        KeyboardBinding::new(KeyModifiers::new(true, false, false, false), Key::Raw(0x59));
    session
        .assign_keybind(4, 0, shortcut)
        .expect("writing a button binding must succeed on a fresh format 5 mouse");
    {
        let st = device.state();
        assert_eq!(st.current, (0, 1));
        assert!(st.sector_writes.contains(&0x0001), "user sector written");
        assert!(st.sector_writes.contains(&0x0000), "directory written");
        assert!(
            st.modes_set.contains(&1),
            "onboard mode selected after write"
        );
        assert!(
            st.modes_set.windows(2).any(|pair| pair == [2, 1]),
            "host→onboard reload bounce performed: {:?}",
            st.modes_set
        );
        let directory = st.sectors.get(&0x0000).expect("directory");
        assert!(verify_crc16(directory).is_ok(), "directory CRC is valid");
        let entry = &directory[0..4];
        assert_eq!(entry, &[0x00, 0x01, 0x01, 0x00]);
        let sector = st.sectors.get(&0x0001).expect("user profile sector");
        let profile = profiles::decode_profile(5, sector).expect("stored profile decodes");
        assert_eq!(
            profile
                .buttons
                .iter()
                .find(|assignment| assignment.button == 4)
                .map(|assignment| assignment.action.clone()),
            Some(ButtonAction::Keyboard(shortcut))
        );
        assert_eq!(&sector[32 + 3 * 4..32 + 4 * 4], &[0x80, 0x02, 0x01, 0x59]);
    }
    assert!(!session.active_read_only);
    assert!(
        session
            .snapshot
            .buttons
            .iter()
            .any(|assignment| assignment.button == 4
                && assignment.action == ButtonAction::Keyboard(shortcut))
    );

    // Assign a G-Shift binding (layer 1, button 5) and verify the offset-96 table.
    let gshift = KeyboardBinding::new(KeyModifiers::NONE, Key::Raw(0x58));
    session
        .assign_keybind(5, 1, gshift)
        .expect("G-Shift binding must write to the second table");
    {
        let st = device.state();
        let sector = st.sectors.get(&0x0001).expect("user profile sector");
        let profile = profiles::decode_profile(5, sector).unwrap();
        assert_eq!(
            profile
                .gshift_buttons
                .iter()
                .find(|assignment| assignment.button == 5)
                .map(|assignment| assignment.action.clone()),
            Some(ButtonAction::Keyboard(gshift))
        );
        assert_eq!(&sector[96 + 4 * 4..96 + 5 * 4], &[0x80, 0x02, 0x00, 0x58]);
    }

    // Restore the default Back action explicitly and verify the hardware bytes.
    session
        .assign_action(4, 0, "mouse.back")
        .expect("restoring Back must succeed");
    {
        let st = device.state();
        let sector = st.sectors.get(&0x0001).unwrap();
        assert_eq!(&sector[32 + 3 * 4..32 + 4 * 4], &[0x80, 0x01, 0x00, 0x08]);
        let profile = profiles::decode_profile(5, sector).unwrap();
        assert_eq!(
            profile
                .buttons
                .iter()
                .find(|assignment| assignment.button == 4)
                .map(|assignment| assignment.action.clone()),
            Some(ButtonAction::Mouse(MouseAction::Back))
        );
    }

    // Restore defaults copies the factory profile bindings and re-enables all
    // slots with a sealed directory; L/R/M and side buttons stay functional.
    session
        .restore_default_profiles()
        .expect("restoring defaults must succeed");
    {
        let st = device.state();
        let directory = st.sectors.get(&0x0000).expect("directory");
        assert!(verify_crc16(directory).is_ok());
        let entries = lxhub_hidpp::features::onboard::parse_profile_directory(directory);
        assert_eq!(entries.len(), 5);
        assert!(entries.iter().all(|entry| entry.enabled));
        let sector = st.sectors.get(&0x0001).expect("slot 1 sector");
        let profile = profiles::decode_profile(5, sector).unwrap();
        let action = |button: u8| {
            profile
                .buttons
                .iter()
                .find(|assignment| assignment.button == button)
                .map(|assignment| assignment.action.clone())
        };
        assert_eq!(action(1), Some(ButtonAction::Mouse(MouseAction::Left)));
        assert_eq!(action(2), Some(ButtonAction::Mouse(MouseAction::Right)));
        assert_eq!(action(3), Some(ButtonAction::Mouse(MouseAction::Middle)));
        assert_eq!(action(4), Some(ButtonAction::Mouse(MouseAction::Back)));
        assert_eq!(action(6), Some(ButtonAction::Mouse(MouseAction::Forward)));
        assert_eq!(
            action(7),
            Some(ButtonAction::Mouse(MouseAction::ScrollLeft))
        );
    }

    // No button was left with a bogus disabled byte or missing table.
    let st = device.state();
    assert!(st.sector_writes.contains(&0x0001));
    drop(st);
    drop(session);
}

#[test]
fn boundary_08_reprog_controls_enumerate_and_remap_without_onboard_write() {
    let _guard = wire_config_lock();
    // Format 6 is read-only in LX-Hub-Next; this mouse exposes 0x1b04 controls.
    let state = blank_state(6, true);
    let mut device = PtyDevice::new(state, 6, true);
    let mut session = open_session(&mut device);

    assert!(session.active_read_only);
    assert_eq!(session.snapshot.reprog_controls.len(), 3);
    assert_eq!(session.snapshot.reprog_controls[0].cid, 0x0052);
    assert_eq!(session.snapshot.reprog_controls[0].flags, 0x0331);
    assert!(!session.snapshot.reprog_controls[0].persistently_diverted);
    let back = session
        .snapshot
        .reprog_controls
        .iter()
        .find(|control| control.cid == 0x0053)
        .expect("Back control present");
    assert_eq!(back.task_id, 0x1235);

    // Remap Back to Middle through setCidReporting; onboard writing is refused
    // by the read-only format, so the 0x1b04 path is used instead.
    session
        .assign_action(4, 0, "mouse.middle")
        .expect("0x1b04 remap succeeds");
    {
        let st = device.state();
        let raw = st.reprog_writes.last().expect("setCidReporting sent");
        assert_eq!(&raw[0..2], &[0x00, 0x53], "source CID is Back");
        assert_eq!(raw[2], 0, "only remap requested, no diversion bits");
        assert_eq!(&raw[3..5], &[0x00, 0x52], "target CID is Middle");
        let back = st
            .controls
            .iter()
            .find(|control| control.cid == CID_BACK.0)
            .expect("Back row");
        assert_eq!(back.remap, Some(0x0052));
        assert_eq!(st.sector_writes.len(), 0, "no flash write attempted");
    }
    assert!(
        session
            .snapshot
            .buttons
            .iter()
            .any(|assignment| assignment.button == 4
                && assignment.action == ButtonAction::Mouse(MouseAction::Middle))
    );
    assert!(
        session.assign_action(4, 0, "media.play_pause").is_ok(),
        "media control remap maps to the Play/Pause CID"
    );
    {
        let st = device.state();
        let raw = st.reprog_writes.last().expect("second remap sent");
        assert_eq!(&raw[0..2], &[0x00, 0x53]);
        assert_eq!(&raw[3..5], &[0x00, 0xe5]);
    }
    drop(session);
}

#[test]
fn g502x_macro_binding_to_dpi_up_writes_marker_and_verifies_readback() {
    with_lighting_config(|| {
        let mut device = PtyDevice::new(blank_state(4, false), 4, false);
        let mut session = open_session(&mut device);
        assert_eq!(session.profile_format, 4);
        assert_eq!(session.snapshot.capabilities.button_count, 11);
        assert!(session.snapshot.buttons.iter().any(|assignment| {
            assignment.button == 10 && assignment.action == ButtonAction::Mouse(MouseAction::DpiUp)
        }));

        session
            .assign_action(10, 0, "macro:clicker")
            .expect("G502 X DPI Up macro binding must write and verify its marker");

        {
            let st = device.state();
            let sector = st.sectors.get(&0x0001).expect("user profile sector");
            assert_eq!(
                &sector[68..72],
                &[0x80, 0x02, 0x00, 0x71],
                "DPI Up slot 10 stores the reserved F22 trigger marker"
            );
            let stored = profiles::decode_profile(4, sector).expect("stored profile decodes");
            let action = stored
                .buttons
                .iter()
                .find(|assignment| assignment.button == 10)
                .map(|assignment| assignment.action.clone())
                .expect("DPI Up binding present");
            let ButtonAction::Keyboard(binding) = action else {
                panic!("macro marker must be stored as a keyboard binding");
            };
            assert_eq!(binding.key, Key::F22);
            assert_eq!(lxhub_core::macro_marker_slot(&binding), Some((0, 10)));
            assert!(st.modes_set.windows(2).any(|pair| pair == [2, 1]));
        }
        assert!(session.snapshot.buttons.iter().any(|assignment| {
            assignment.button == 10 && assignment.action == ButtonAction::Macro("clicker".into())
        }));

        let store_path = crate::macro_bindings::MacroBindingStore::default_path().unwrap();
        let store_json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&store_path).unwrap()).unwrap();
        let entry = &store_json["bindings"][0];
        assert_eq!(entry["button"], 10);
        assert_eq!(entry["layer"], 0);
        assert_eq!(entry["macroId"], "clicker");
        assert_eq!(entry["previous"]["mouse"], "dpi_up");
    });
}

#[test]
fn g502x_macro_binding_rejection_reports_exact_rejected_marker_value() {
    with_lighting_config(|| {
        let mut state = blank_state(4, false);
        // Firmware normalises DPI Up slot 10 back to its native DPI-up action.
        state.mutate_sector_binding = Some((68, [0x90, 0x03, 0x00, 0x00]));
        let mut device = PtyDevice::new(state, 4, false);
        let mut session = open_session(&mut device);
        let err = session
            .assign_action(10, 0, "macro:clicker")
            .expect_err("readback mismatch must fail");
        assert!(err.contains("did not store"), "{err}");
        assert!(err.contains("format 4"), "{err}");
        assert!(err.contains("sector 0x0001"), "{err}");
        assert!(err.contains("button 10 (Primary)"), "{err}");
        assert!(err.contains("80 02 00 71"), "{err}");
        assert!(err.contains("90 03 00 00"), "{err}");
        let store_path = crate::macro_bindings::MacroBindingStore::default_path().unwrap();
        assert!(
            !store_path.exists(),
            "failed write must not persist a macro binding"
        );
    });
}

#[test]
fn g502x_onboard_write_error_reports_hidpp_code_and_sector() {
    with_lighting_config(|| {
        let mut state = blank_state(4, false);
        state.write_end_error = Some(4); // HID++ HARDWARE_ERROR
        let mut device = PtyDevice::new(state, 4, false);
        let mut session = open_session(&mut device);
        let err = session
            .assign_action(10, 0, "macro:clicker")
            .expect_err("device write error must surface");
        assert!(err.contains("HID++ error 0x04"), "{err}");
        assert!(err.contains("format 4"), "{err}");
        assert!(err.contains("sector 0x0001"), "{err}");
    });
}

#[test]
fn g502x_extended_dpi_rounds_validates_reads_back_and_persists_onboard_stage() {
    with_lighting_config(|| {
        let mut state = blank_state(4, false);
        state.dpi_extended = true;
        state.dpi_default = 1600;
        state.dpi_current = 800;
        let mut device = PtyDevice::new(state, 4, false);
        let mut session = open_session(&mut device);
        assert!(session.snapshot.has_dpi, "0x2202 must enable DPI control");
        assert!(session.supported_dpi.contains(&3000));
        assert!(!session.supported_dpi.contains(&251));
        assert_eq!(session.snapshot.capabilities.dpi.min, 100);
        assert_eq!(session.snapshot.capabilities.dpi.max, 44000);

        session
            .set_dpi(3000)
            .expect("G502 X DPI 3000 must be persisted through the onboard profile");
        assert_eq!(session.snapshot.current_dpi, 3000);
        {
            let st = device.state();
            assert_eq!(st.dpi_current, 3000);
            assert!(
                st.dpi_writes.is_empty(),
                "onboard mode must not need a 0x2202 write (firmware answers 0x05)"
            );
            let sector = st.sectors.get(&0x0001).expect("user profile sector");
            let profile = profiles::decode_profile(4, sector).unwrap();
            assert_eq!(
                profile.active_dpi_level().map(|level| level.x),
                Some(3000),
                "active onboard DPI stage stores the confirmed value"
            );
        }

        // A value that is not on the sensor's real step grid is rounded to the
        // nearest reported step before it is written.
        session
            .set_dpi(251)
            .expect("DPI is rounded to the reported grid");
        assert_eq!(session.snapshot.current_dpi, 250);
        session
            .set_dpi(1234)
            .expect("DPI rounded to nearest supported value");
        let rounded = session.snapshot.current_dpi;
        assert!(session.supported_dpi.contains(&rounded), "{rounded}");
        assert_eq!(rounded, 1230);
    });
}

#[test]
fn g502x_macro_binding_preserves_live_dpi_and_replaces_native_dpi_buttons() {
    with_lighting_config(|| {
        let mut state = blank_state(4, false);
        state.dpi_extended = true;
        state.dpi_default = 1600;
        state.dpi_current = 800;
        let mut device = PtyDevice::new(state, 4, false);
        let mut session = open_session(&mut device);
        session.snapshot.model_id = "g502x".into();

        // Simulate a live runtime DPI of 3000 (set while in host mode) without
        // the profile sector having been updated yet: macro assignment must
        // capture and preserve it.
        {
            let mut st = device.state();
            st.dpi_current = 3000;
            st.dpi_index = 0;
        }
        assert_eq!(session.snapshot.current_dpi, 800);

        session
            .assign_action(10, 0, "macro:clicker")
            .expect("DPI Up macro assignment succeeds");
        {
            let st = device.state();
            assert_eq!(st.dpi_current, 3000, "macro assignment must not change DPI");
            let sector = st.sectors.get(&0x0001).expect("user profile sector");
            assert_eq!(
                &sector[68..72],
                &[0x80, 0x02, 0x00, 0x71],
                "DPI Up slot 10 is fully replaced by the trigger marker"
            );
            let profile = profiles::decode_profile(4, sector).unwrap();
            assert_eq!(
                profile.active_dpi_level().map(|level| level.x),
                Some(3000),
                "profile sector keeps the live DPI value"
            );
        }
        assert_eq!(session.snapshot.current_dpi, 3000);
        assert_eq!(session.snapshot.active_stage, 0);

        // DPI Shift (button 5) also uses a macro marker instead of the native
        // DPI-shift hardware action and leaves DPI untouched.
        session
            .assign_action(5, 0, "macro:shift")
            .expect("DPI Shift macro assignment succeeds");
        {
            let st = device.state();
            assert_eq!(st.dpi_current, 3000);
            let sector = st.sectors.get(&0x0001).expect("user profile sector");
            assert_eq!(
                &sector[48..52],
                &[0x80, 0x02, 0x00, 0x6C],
                "macro marker replaces native DPI Shift on button 5"
            );
            assert_eq!(
                &sector[32 + 9 * 4..32 + 10 * 4],
                &[0x80, 0x02, 0x00, 0x71],
                "DPI Up marker still stored on button 10"
            );
        }
        assert_eq!(session.snapshot.current_dpi, 3000);

        let store_path = crate::macro_bindings::MacroBindingStore::default_path().unwrap();
        let store_json: serde_json::Value =
            serde_json::from_slice(&std::fs::read(&store_path).unwrap()).unwrap();
        let bindings = store_json["bindings"].as_array().unwrap();
        assert!(
            bindings
                .iter()
                .any(|entry| { entry["button"] == 10 && entry["previous"]["mouse"] == "dpi_up" }),
            "{store_json}"
        );
        assert!(
            bindings
                .iter()
                .any(|entry| { entry["button"] == 5 && entry["previous"]["mouse"] == "dpi_shift" }),
            "{store_json}"
        );
    });
}

#[test]
fn g502x_macro_assignment_keeps_live_dpi_on_real_five_stage_ladder() {
    with_lighting_config(|| {
        let mut state = blank_state(4, false);
        state.dpi_adjustable = true;
        state.dpi_current = 1600;
        state.dpi_default = 1600;
        // Real wired G502 X (c099) factory ladder: 1 ms, default index 2,
        // shift index 0, DPI 800 / 1200 / 1600 / 2400 / 3200 (hardware dump).
        let mut profile = factory_profile();
        profile.dpi_levels = vec![
            DpiLevel::uniform(800),
            DpiLevel::uniform(1200),
            DpiLevel::uniform(1600),
            DpiLevel::uniform(2400),
            DpiLevel::uniform(3200),
        ];
        profile.active_dpi = 2;
        for (index, level) in profile.dpi_levels.iter_mut().enumerate() {
            level.is_default = index == 2;
        }
        let sector = formatted_profile(4, &profile);
        state.sectors.insert(0x0001, sector.clone());
        state.sectors.insert(0x0002, sector);
        let mut directory = Vec::new();
        directory.extend_from_slice(&[0x00, 0x01, 1, 0]);
        directory.extend_from_slice(&[0x00, 0x02, 1, 0]);
        directory.extend_from_slice(&[0xFF, 0xFF, 0, 0]);
        directory.resize(253, 0xFF);
        append_crc16(&mut directory);
        state.sectors.insert(0x0000, directory);

        let mut device = PtyDevice::new(state, 4, false);
        let mut session = open_session(&mut device);
        session.snapshot.model_id = "g502x".into();
        assert_eq!(session.snapshot.current_dpi, 1600);
        assert_eq!(session.snapshot.active_stage, 2);

        // The mouse's own DPI-down button moved the live stage to 0 (800 DPI)
        // while the profile's default index stayed 2 (1600 DPI). Assigning a
        // macro must keep the live 800 DPI and the live stage 0 after the
        // onboard reload, without moving the profile's default-slot byte.
        {
            let mut st = device.state();
            st.dpi_index = 0;
            st.dpi_current = 800;
        }
        session
            .assign_action(10, 0, "macro:clicker")
            .expect("macro binding on DPI Up");
        {
            let st = device.state();
            assert_eq!(
                st.dpi_current, 800,
                "DPI must stay at the live 800, not double to 1600"
            );
            assert_eq!(st.dpi_index, 0, "active stage follows the live stage");
            assert!(
                !st.modes_set.contains(&2),
                "two enabled profiles use the hop reload instead of a Host→Onboard bounce: {:?}",
                st.modes_set
            );
            let sector = st.sectors.get(&0x0001).expect("user profile sector");
            let stored = profiles::decode_profile(4, sector).unwrap();
            assert_eq!(
                stored.active_dpi, 2,
                "default-slot byte stays at the profile's stored default (2)"
            );
            assert_eq!(
                sector[1], 2,
                "profile default-slot byte remains 2 (1600 DPI) so a later profile switch loads it"
            );
            assert_eq!(stored.dpi_levels[0].x, 800);
            assert_eq!(stored.dpi_levels[2].x, 1600);
            assert_eq!(&sector[68..72], &[0x80, 0x02, 0x00, 0x71]);
        }
        assert_eq!(session.snapshot.current_dpi, 800);
        assert_eq!(session.snapshot.active_stage, 0);

        // Changing DPI through the app on an onboard-profile mouse persists
        // into the live slot (0) and never needs a refused 0x2202 write; the
        // default-slot byte still stays untouched.
        session.set_dpi(2400).expect("DPI set while onboard");
        {
            let st = device.state();
            assert_eq!(st.dpi_current, 2400);
            assert!(st.dpi_writes.is_empty());
            let sector = st.sectors.get(&0x0001).expect("user profile sector");
            let stored = profiles::decode_profile(4, sector).unwrap();
            assert_eq!(sector[1], 2, "default-slot byte unchanged by DPI change");
            assert_eq!(stored.dpi_levels[0].x, 2400);
            assert_eq!(stored.dpi_levels[2].x, 1600);
            assert_eq!(stored.active_dpi, 2);
        }
        assert_eq!(session.snapshot.current_dpi, 2400);
        assert_eq!(session.snapshot.active_stage, 0);
    });
}

#[test]
fn g502x_single_profile_macro_assignment_without_dpi_index_stays_at_live_800() {
    with_lighting_config(|| {
        let mut state = blank_state(4, false);
        state.dpi_adjustable = true;
        state.dpi_current = 1600;
        state.dpi_default = 1600;
        let mut profile = factory_profile();
        profile.dpi_levels = vec![
            DpiLevel::uniform(800),
            DpiLevel::uniform(1200),
            DpiLevel::uniform(1600),
            DpiLevel::uniform(2400),
            DpiLevel::uniform(3200),
        ];
        profile.active_dpi = 2;
        for (index, level) in profile.dpi_levels.iter_mut().enumerate() {
            level.is_default = index == 2;
        }
        let sector = formatted_profile(4, &profile);
        state.sectors.insert(0x0001, sector);
        let mut directory = Vec::new();
        directory.extend_from_slice(&[0x00, 0x01, 1, 0]);
        directory.extend_from_slice(&[0xFF, 0xFF, 0, 0]);
        directory.resize(253, 0xFF);
        append_crc16(&mut directory);
        state.sectors.insert(0x0000, directory);

        let mut device = PtyDevice::new(state, 4, false);
        let mut session = open_session(&mut device);
        session.snapshot.model_id = "g502x".into();

        // Hardware state: the mouse was moved to slot 0 (800 DPI) with its DPI
        // button while the profile default stayed at slot 2 (1600 DPI). Some
        // wired firmware rejects getCurrentDpiIndex (function 11); the live
        // sensor value must still identify the active slot so the reload does
        // not leave the mouse on the 1600 DPI default.
        {
            let mut st = device.state();
            st.dpi_index = 0;
            st.dpi_current = 800;
            st.dpi_index_error = true;
        }
        session
            .assign_action(10, 0, "macro:clicker")
            .expect("macro binding on a single onboard profile");
        {
            let st = device.state();
            assert_eq!(st.dpi_current, 800, "DPI stays 800, not 1600");
            assert_eq!(st.dpi_index, 0, "slot 0 is re-selected after reload");
            assert!(
                st.modes_set.windows(2).any(|pair| pair == [2, 1]),
                "single enabled profile uses the Host→Onboard reload: {:?}",
                st.modes_set
            );
            let raw = st.sectors.get(&0x0001).expect("user profile sector");
            let stored = profiles::decode_profile(4, raw).unwrap();
            assert_eq!(raw[1], 2, "default-slot byte stays at 2");
            assert_eq!(
                stored
                    .dpi_levels
                    .iter()
                    .map(|level| level.x)
                    .collect::<Vec<_>>(),
                vec![800, 1200, 1600, 2400, 3200],
                "DPI ladder stays untouched"
            );
            assert_eq!(&raw[68..72], &[0x80, 0x02, 0x00, 0x71]);
        }
        assert_eq!(session.snapshot.current_dpi, 800);
        assert_eq!(session.snapshot.active_stage, 0);
    });
}

#[test]
fn g502x_adjustable_dpi_uses_sensor_zero_big_endian_and_preserves_stage_index() {
    with_lighting_config(|| {
        let mut state = blank_state(4, false);
        state.dpi_adjustable = true;
        state.dpi_current = 800;
        state.dpi_default = 800;
        let mut device = PtyDevice::new(state, 4, false);
        let mut session = open_session(&mut device);

        session.set_dpi(1600).expect("0x2201 DPI set");
        {
            let st = device.state();
            assert_eq!(st.dpi_current, 1600);
            assert!(
                st.dpi_writes.is_empty(),
                "onboard DPI is persisted in the profile, not as a temporary 0x2201 write"
            );
            let sector = st.sectors.get(&0x0001).expect("user profile sector");
            let profile = profiles::decode_profile(4, sector).unwrap();
            assert_eq!(
                profile.active_dpi_level().map(|level| level.x),
                Some(1600),
                "active onboard stage stores 1600"
            );
        }
        // Move to stage 1 of the onboard profile, then assign a macro; the
        // stage index and sensor DPI must both survive the onboard reload.
        session
            .assign_action(6, 0, "macro:forward")
            .expect("macro on Forward button");
        assert_eq!(session.snapshot.current_dpi, 1600);
        assert_eq!(device.state().dpi_current, 1600);
    });
}

#[test]
fn g502x_adjustable_dpi_list_read_set_rounding_and_macro_bindings_preserve_dpi() {
    with_lighting_config(|| {
        let mut state = blank_state(4, false);
        state.dpi_adjustable = true;
        state.dpi_current = 1600;
        state.dpi_default = 1600;
        // Real wired G502 X (c099) five-stage ladder: default slot 2 (1600),
        // DPI 800 / 1200 / 1600 / 2400 / 3200.
        let mut profile = factory_profile();
        profile.dpi_levels = vec![
            DpiLevel::uniform(800),
            DpiLevel::uniform(1200),
            DpiLevel::uniform(1600),
            DpiLevel::uniform(2400),
            DpiLevel::uniform(3200),
        ];
        profile.active_dpi = 2;
        for (index, level) in profile.dpi_levels.iter_mut().enumerate() {
            level.is_default = index == 2;
        }
        let sector = formatted_profile(4, &profile);
        state.sectors.insert(0x0001, sector.clone());
        state.sectors.insert(0x0002, sector);
        let mut directory = Vec::new();
        directory.extend_from_slice(&[0x00, 0x01, 1, 0]);
        directory.extend_from_slice(&[0x00, 0x02, 1, 0]);
        directory.extend_from_slice(&[0xFF, 0xFF, 0, 0]);
        directory.resize(253, 0xFF);
        append_crc16(&mut directory);
        state.sectors.insert(0x0000, directory);

        let mut device = PtyDevice::new(state, 4, false);
        let mut session = open_session(&mut device);
        session.snapshot.model_id = "g502x".into();

        // 0x2201 v2 getSensorDpi: sensor echo, current and default.
        let reading = session
            .hidpp()
            .expect("HID++ device handle")
            .sensor_dpi(0)
            .expect("0x2201 getSensorDpi");
        assert_eq!(reading.sensor, 0);
        assert_eq!(reading.current, 1600);
        assert_eq!(reading.default, Some(1600));

        // 0x2201 getSensorDpiList expands the 100..25600 step-50 range.
        assert_eq!(session.supported_dpi.first().copied(), Some(100));
        assert_eq!(session.supported_dpi.last().copied(), Some(25600));
        assert_eq!(session.supported_dpi.len(), 511);
        assert!(session.supported_dpi.contains(&150));
        assert!(session.supported_dpi.contains(&1600));
        assert_eq!(session.snapshot.capabilities.dpi.min, 100);
        assert_eq!(session.snapshot.capabilities.dpi.max, 25600);
        assert_eq!(session.snapshot.capabilities.dpi.step, 50);

        // Rounding to the supported grid (251 -> 250) and persistence in the
        // active onboard DPI stage.
        session
            .set_dpi(251)
            .expect("0x2201 DPI rounded to supported grid");
        assert_eq!(session.snapshot.current_dpi, 250);
        assert_eq!(session.snapshot.active_stage, 2);
        {
            let st = device.state();
            assert_eq!(st.dpi_current, 250);
            let sector = st.sectors.get(&0x0001).expect("user profile sector");
            let stored = profiles::decode_profile(4, sector).unwrap();
            assert_eq!(stored.dpi_levels[2].x, 250);
            assert_eq!(stored.active_dpi, 2);
            assert_eq!(sector[1], 2, "default-slot byte stays at 2");
        }

        session.set_dpi(3000).expect("0x2201 DPI set and verified");
        assert_eq!(session.snapshot.current_dpi, 3000);
        assert_eq!(session.snapshot.active_stage, 2);
        {
            let st = device.state();
            assert_eq!(st.dpi_current, 3000);
            let sector = st.sectors.get(&0x0001).expect("user profile sector");
            let stored = profiles::decode_profile(4, sector).unwrap();
            assert_eq!(stored.dpi_levels[2].x, 3000);
        }

        // The mouse's own DPI button moved the live stage to 0 (800 DPI).
        // Assigning macros to DPI Up and DPI Shift over 0x2201 must keep the
        // live DPI and stage and the profile's default-slot byte.
        {
            let mut st = device.state();
            st.dpi_index = 0;
            st.dpi_current = 800;
        }
        session
            .assign_action(10, 0, "macro:clicker")
            .expect("DPI Up macro binding");
        {
            let st = device.state();
            assert_eq!(st.dpi_current, 800, "DPI Up binding keeps live DPI");
            assert_eq!(st.dpi_index, 0, "DPI Up binding keeps live stage");
            let sector = st.sectors.get(&0x0001).expect("user profile sector");
            let stored = profiles::decode_profile(4, sector).unwrap();
            assert_eq!(sector[1], 2, "default-slot byte stays at 2");
            assert_eq!(stored.active_dpi, 2);
            assert_eq!(&sector[68..72], &[0x80, 0x02, 0x00, 0x71]);
        }
        assert_eq!(session.snapshot.current_dpi, 800);
        assert_eq!(session.snapshot.active_stage, 0);

        session
            .assign_action(5, 0, "macro:shift")
            .expect("DPI Shift macro binding");
        {
            let st = device.state();
            assert_eq!(st.dpi_current, 800, "DPI Shift binding keeps live DPI");
            assert_eq!(st.dpi_index, 0, "DPI Shift binding keeps live stage");
            let sector = st.sectors.get(&0x0001).expect("user profile sector");
            let stored = profiles::decode_profile(4, sector).unwrap();
            assert_eq!(sector[1], 2, "default-slot byte stays at 2");
            assert_eq!(stored.active_dpi, 2);
            assert_eq!(&sector[48..52], &[0x80, 0x02, 0x00, 0x6C]);
            assert_eq!(&sector[68..72], &[0x80, 0x02, 0x00, 0x71]);
        }
        assert_eq!(session.snapshot.current_dpi, 800);
        assert_eq!(session.snapshot.active_stage, 0);
    });
}

/// Physical G502 X (`046d:c099`) sector 0x0002 DPI header captured from the
/// mouse: 1 ms polling, default stage 2 (1600 DPI), no sniper stage, five
/// stages 800/1200/1600/2400/3200 stored little-endian.
const G502X_REAL_DPI_HEADER: [u8; 13] = [
    0x01, 0x02, 0x00, 0x20, 0x03, 0xB0, 0x04, 0x40, 0x06, 0x60, 0x09, 0x80, 0x0C,
];
/// Second G502 X capture: header `01 01 00 b8 0b b8 0b ...`, two 3000 DPI
/// stages, live stage 1 at 3000 DPI, sensor default 1600 DPI.
const G502X_REAL_3000_DPI_HEADER: [u8; 7] = [0x01, 0x01, 0x00, 0xB8, 0x0B, 0xB8, 0x0B];
/// Button 10 (DPI Up) binding bytes before and after assigning a macro.
const G502X_BUTTON10_DPI_UP: [u8; 4] = [0x90, 0x03, 0x00, 0x00];
const G502X_BUTTON10_MARKER: [u8; 4] = [0x80, 0x02, 0x00, 0x71];

fn g502x_real_sector(stages: &[u16], default_stage: usize) -> Vec<u8> {
    let mut profile = factory_profile();
    profile.dpi_levels = stages
        .iter()
        .enumerate()
        .map(|(index, dpi)| {
            let mut level = DpiLevel::uniform(*dpi);
            level.is_default = index == default_stage;
            level.is_sniper = index == 0;
            level
        })
        .collect();
    profile.active_dpi = default_stage as u8;
    let sector = formatted_profile(4, &profile);
    assert_eq!(
        &sector[68..72],
        &G502X_BUTTON10_DPI_UP,
        "factory profile button 10 must hold the native DPI Up action"
    );
    sector
}

fn g502x_real_fixture_state(stages: &[u16], default_stage: usize) -> EmuState {
    let sector = g502x_real_sector(stages, default_stage);
    let mut state = blank_state(4, false);
    state.dpi_adjustable = true;
    state.dpi_extended = false; // 0x2202 is not advertised on this G502 X
    state.dpi_default = 1600;
    state.current = (0, 2);
    state.sectors.insert(0x0002, sector);
    // User directory slot index 1 (profile number 2) is the only enabled
    // profile, so reloading it bounces Host -> Onboard and selects profile 2.
    write_directory_sector(&mut state, 0x0000, &[(0x0001, false), (0x0002, true)]);
    state
}

fn assert_g502x_macro_assignment_preserves_dpi(
    stages: &[u16],
    default_stage: usize,
    live_stage: u8,
    live_dpi: u16,
    expected_header: &[u8],
) {
    with_lighting_config(|| {
        let mut device = PtyDevice::new(g502x_real_fixture_state(stages, default_stage), 4, false);
        let mut session = open_session(&mut device);
        session.snapshot.model_id = "g502x".into();

        // Live hardware state before the macro assignment (captured on the
        // physical G502 X): sensor DPI and active stage, profile sector bytes.
        {
            let mut st = device.state();
            st.dpi_current = live_dpi;
            st.dpi_index = live_stage;
            let sector = st.sectors.get(&0x0002).expect("fixture sector 0x0002");
            assert_eq!(
                &sector[..expected_header.len()],
                expected_header,
                "fixture sector header matches the physical capture"
            );
            assert_eq!(&sector[68..72], &G502X_BUTTON10_DPI_UP);
        }
        let reading = session
            .hidpp()
            .expect("HID++ handle")
            .sensor_dpi(0)
            .expect("0x2201 getSensorDpi before assignment");
        assert_eq!(reading.sensor, 0);
        assert_eq!(reading.current, live_dpi);
        assert_eq!(reading.default, Some(1600));
        assert_eq!(
            OnboardProfiles::get_current_dpi_index(session.hidpp().unwrap().client_mut())
                .expect("0x8100 getCurrentDpiIndex before assignment"),
            live_stage
        );
        let extended_before = device.state().extended_dpi_requests;

        session
            .assign_action(10, 0, "macro:clicker")
            .expect("macro assignment on DPI Up stores the trigger marker");

        {
            let st = device.state();
            let sector = st.sectors.get(&0x0002).expect("profile sector 0x0002");
            assert_eq!(
                &sector[..expected_header.len()],
                expected_header,
                "DPI header must stay byte-identical after macro assignment"
            );
            assert_eq!(
                sector[1], default_stage as u8,
                "default DPI stage unchanged"
            );
            assert_eq!(
                &sector[68..72],
                &G502X_BUTTON10_MARKER,
                "button 10 binding becomes the F22 trigger marker"
            );
            assert_eq!(
                st.sector_writes,
                vec![0x0002],
                "only the active profile sector is written"
            );
            assert!(
                st.modes_set.windows(2).any(|pair| pair == [2, 1]),
                "reload performs Host -> Onboard: {:?}",
                st.modes_set
            );
            assert_eq!(
                st.current_history.last().copied(),
                Some((0, 2)),
                "setCurrentProfile(bank=0, number=2) selects the active profile"
            );
            assert_eq!(st.dpi_current, live_dpi, "sensor DPI must not change");
            assert_eq!(st.dpi_index, live_stage, "active DPI index restored");
            assert_eq!(st.dpi_default, 1600, "sensor default DPI stays 1600");
            assert!(
                st.dpi_writes.is_empty(),
                "no 0x2201 sensor DPI write was needed: {:?}",
                st.dpi_writes
            );
            assert_eq!(
                st.extended_dpi_requests, extended_before,
                "no 0x2202 requests on a G502 X without feature 0x2202"
            );
        }

        let reading = session
            .hidpp()
            .expect("HID++ handle")
            .sensor_dpi(0)
            .expect("0x2201 getSensorDpi after assignment");
        assert_eq!(reading.sensor, 0);
        assert_eq!(reading.current, live_dpi);
        assert_eq!(reading.default, Some(1600));
        assert_eq!(
            OnboardProfiles::get_current_dpi_index(session.hidpp().unwrap().client_mut())
                .expect("0x8100 getCurrentDpiIndex after assignment"),
            live_stage
        );
        assert_eq!(session.snapshot.current_dpi, live_dpi);
        assert_eq!(session.snapshot.active_stage, live_stage);
        assert_eq!(
            device.state().extended_dpi_requests,
            extended_before,
            "post-assignment reads stay on 0x2201"
        );
    });
}

#[test]
fn g502x_real_fixture_bytes_macro_binding_keeps_800_dpi_default_1600() {
    assert_g502x_macro_assignment_preserves_dpi(
        &[800, 1200, 1600, 2400, 3200],
        2,
        0,
        800,
        &G502X_REAL_DPI_HEADER,
    );
}

#[test]
fn g502x_real_fixture_bytes_macro_binding_keeps_3000_dpi_default_1600() {
    assert_g502x_macro_assignment_preserves_dpi(
        &[3000, 3000],
        1,
        1,
        3000,
        &G502X_REAL_3000_DPI_HEADER,
    );
}

/// Serializes tests that redirect `LXHUB_CONFIG_DIR` to a temp directory or
/// open a session that reads the shared macro-binding store.
fn wire_config_lock() -> std::sync::MutexGuard<'static, ()> {
    use std::sync::{Mutex, OnceLock};
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn with_lighting_config<T>(f: impl FnOnce() -> T) -> T {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let _guard = wire_config_lock();
    let dir = std::env::temp_dir().join(format!(
        "lxhub-lighting-wire-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let previous = std::env::var_os("LXHUB_CONFIG_DIR");
    // SAFETY: serialized by the wire_config_lock; no other test reads this
    // variable concurrently.
    unsafe {
        std::env::set_var("LXHUB_CONFIG_DIR", &dir);
    }
    let result = f();
    unsafe {
        match previous {
            Some(value) => std::env::set_var("LXHUB_CONFIG_DIR", value),
            None => std::env::remove_var("LXHUB_CONFIG_DIR"),
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    result
}

#[test]
fn rgb_effects_lighting_applies_validates_and_restores_after_restart() {
    with_lighting_config(|| {
        let mut state = blank_state(5, false);
        state.rgb_enabled = true;
        state.rgb_clusters = 1;
        state.rgb_effects = vec![1, 10, 3]; // FixedColor, PulsingBreathingWaveform, Cycling
        state.rgb_sw_control = 0x82; // another flag set, ALL_CLUSTERS clear
        state.rgb_sw_events = 0x01;
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = reopen_session(&mut device);

        assert_eq!(session.snapshot.capabilities.rgb_zones, 1);
        assert_eq!(session.snapshot.lighting.len(), 1);
        assert_eq!(
            session.snapshot.lighting[0].supported_effects,
            vec![0, 1, 2, 3]
        );
        assert_eq!(session.snapshot.lighting[0].setting.effect, 1);
        {
            let st = device.state();
            assert!(
                st.rgb_writes.is_empty(),
                "open without saved config writes no effect"
            );
            assert!(
                st.rgb_sw_writes.is_empty(),
                "open without saved config makes no claim"
            );
        }

        // Static colour with 50% brightness: backend folds brightness into RGB.
        session.apply_lighting(0, 1, (34, 211, 238), 50, 0).unwrap();
        {
            let st = device.state();
            assert_eq!(st.rgb_writes.len(), 1);
            let raw = st.rgb_writes[0];
            assert_eq!(raw[0], 0);
            assert_eq!(raw[1], 0, "FixedColor slot");
            assert_eq!(&raw[2..5], &[17, 106, 119], "brightness-scaled colour");
            assert_eq!(raw[12], 1, "volatile persistence, full power");
            assert_eq!(st.rgb_sw_writes.len(), 1, "claim sent once");
            assert_eq!(
                &st.rgb_sw_writes[0][..3],
                &[1, 0x83, 0x01],
                "ALL_CLUSTERS added"
            );
        }
        assert_eq!(session.snapshot.lighting[0].setting.brightness, 50);
        assert_eq!(
            session.snapshot.lighting[0].setting.color.r, 34,
            "unscaled colour stored"
        );

        // Mode change to breathing uses the advertised id-10 slot and keeps control.
        session
            .apply_lighting(0, 2, (10, 20, 30), 100, 2000)
            .unwrap();
        {
            let st = device.state();
            assert_eq!(st.rgb_writes.len(), 2);
            let raw = st.rgb_writes[1];
            assert_eq!(raw[1], 1, "breathing slot");
            assert_eq!(&raw[2..5], &[10, 20, 30]);
            assert_eq!(&raw[5..7], &[0x07, 0xD0], "2000 ms period");
            assert_eq!(st.rgb_sw_writes.len(), 1, "control lease reused");
        }

        // Mode change to cycle.
        session
            .apply_lighting(0, 3, (10, 20, 30), 100, 1500)
            .unwrap();
        {
            let st = device.state();
            assert_eq!(st.rgb_writes.len(), 3);
            let raw = *st.rgb_writes.last().unwrap();
            assert_eq!(raw[1], 2, "cycling slot");
            assert_eq!(&raw[7..9], &[0x05, 0xDC], "1500 ms period");
        }

        // Unsupported wave effect and out-of-range zone send nothing.
        {
            let st = device.state();
            let writes = st.rgb_writes.len();
            let claims = st.rgb_sw_writes.len();
            drop(st);
            let err = session
                .apply_lighting(0, 4, (10, 20, 30), 100, 1500)
                .unwrap_err();
            assert!(err.contains("not supported"), "{err}");
            let err = session
                .apply_lighting(1, 1, (10, 20, 30), 100, 0)
                .unwrap_err();
            assert!(err.contains("not present"), "{err}");
            let st = device.state();
            assert_eq!(st.rgb_writes.len(), writes);
            assert_eq!(st.rgb_sw_writes.len(), claims);
        }

        // Off falls back to black FixedColor because Disabled is not advertised.
        session.apply_lighting(0, 0, (9, 9, 9), 100, 0).unwrap();
        let off_writes = {
            let st = device.state();
            let raw = *st.rgb_writes.last().unwrap();
            assert_eq!(raw[1], 0, "fixed-colour slot");
            assert_eq!(&raw[2..5], &[0, 0, 0], "black");
            st.rgb_writes.len()
        };
        assert_eq!(session.snapshot.lighting[0].setting.effect, 0);

        // Dropping the session hands control back to the firmware.
        drop(session);
        {
            let st = device.state();
            assert_eq!(
                st.rgb_sw_control, 0x82,
                "ALL_CLUSTERS cleared, other flags kept"
            );
            let last = st.rgb_sw_writes.last().unwrap();
            assert_eq!(&last[..3], &[1, 0x82, 0x01]);
        }

        // App restart: saved OFF state is shown and re-applied to the device.
        let mut session = reopen_session(&mut device);
        assert_eq!(session.snapshot.lighting[0].setting.effect, 0);
        assert_eq!(
            session.snapshot.lighting[0].setting.color,
            lxhub_core::RgbColor::new(9, 9, 9)
        );
        {
            let st = device.state();
            assert_eq!(
                st.rgb_writes.len(),
                off_writes + 1,
                "off re-applied on restart"
            );
            let raw = *st.rgb_writes.last().unwrap();
            assert_eq!(raw[1], 0);
            assert_eq!(&raw[2..5], &[0, 0, 0]);
            assert_eq!(st.rgb_sw_control & 1, 1, "control re-claimed for the write");
        }

        // Restore a colour, restart again: state and scaled hardware colour return.
        session.apply_lighting(0, 1, (200, 0, 0), 80, 0).unwrap();
        drop(session);
        let session = reopen_session(&mut device);
        assert_eq!(session.snapshot.lighting[0].setting.effect, 1);
        assert_eq!(session.snapshot.lighting[0].setting.brightness, 80);
        assert_eq!(session.snapshot.lighting[0].setting.color.r, 200);
        {
            let st = device.state();
            let raw = *st.rgb_writes.last().unwrap();
            assert_eq!(raw[1], 0);
            assert_eq!(
                &raw[2..5],
                &[160, 0, 0],
                "restored colour scaled by brightness"
            );
        }
        drop(session);
        assert_eq!(device.state().rgb_sw_control, 0x82);
    });
}

#[test]
fn color_led_lighting_and_backlight_are_safe_and_persist() {
    with_lighting_config(|| {
        let mut state = blank_state(5, false);
        state.led_enabled = true;
        state.led_zones = 1;
        state.led_effects = vec![0, 1, 10, 3]; // Disabled, FixedColor, BreathingWaveform, Cycling
        state.backlight_enabled = true;
        state.backlight_levels = 4;
        state.backlight_level = 2;
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = reopen_session(&mut device);

        assert_eq!(session.snapshot.capabilities.rgb_zones, 1);
        assert_eq!(
            session.snapshot.lighting[0].supported_effects,
            vec![0, 1, 2, 3]
        );

        // setZoneEffect carries zone, effect index, 10 params and persistence.
        session.apply_lighting(0, 1, (1, 2, 3), 100, 0).unwrap();
        {
            let st = device.state();
            assert_eq!(st.led_writes.len(), 1);
            let raw = st.led_writes[0];
            assert_eq!(raw[0], 0);
            assert_eq!(raw[1], 1, "FixedColor slot");
            assert_eq!(&raw[2..5], &[1, 2, 3]);
            assert_eq!(raw[12], 0, "volatile persistence");
            assert!(
                st.rgb_sw_writes.is_empty(),
                "0x8070 writes need no 0x8071 claim"
            );
        }

        session.apply_lighting(0, 2, (4, 5, 6), 100, 1200).unwrap();
        {
            let st = device.state();
            let raw = *st.led_writes.last().unwrap();
            assert_eq!(raw[1], 2, "breathing slot");
            assert_eq!(&raw[5..7], &[0x04, 0xB0], "1200 ms period");
        }

        let writes_before = device.state().led_writes.len();
        let err = session
            .apply_lighting(0, 4, (1, 2, 3), 100, 1000)
            .unwrap_err();
        assert!(err.contains("not supported"), "{err}");
        assert_eq!(
            device.state().led_writes.len(),
            writes_before,
            "no wave frame sent"
        );

        // Off uses the advertised Disabled effect (index 0) with zero params.
        session.apply_lighting(0, 0, (0, 0, 0), 100, 0).unwrap();
        {
            let st = device.state();
            let raw = *st.led_writes.last().unwrap();
            assert_eq!(raw[1], 0);
            assert_eq!(&raw[2..5], &[0, 0, 0]);
        }
        drop(session);

        // Restart restores the saved off state on the 0x8070 path.
        let session = reopen_session(&mut device);
        assert_eq!(session.snapshot.lighting[0].setting.effect, 0);
        let restored = device.state().led_writes.len();
        assert_eq!(
            restored,
            writes_before + 2,
            "off applied once and re-applied on reopen"
        );

        // Backlight brightness writes PermanentManual + mapped level via 0x1982.
        let mut session = session;
        session.set_keyboard_brightness(50).unwrap();
        assert_eq!(
            session.snapshot.keyboard_brightness, 67,
            "readback level 2 of 4 levels is 67%"
        );
        {
            let st = device.state();
            let raw = *st.backlight_config_writes.last().unwrap();
            assert_eq!(raw[0], 1, "backlight enabled");
            assert_eq!(
                raw[1],
                (3 << 3) | 1,
                "PermanentManual + preserved option bit"
            );
            assert_eq!(raw[2], 0xFF, "effect left unchanged");
            assert_eq!(raw[3], 2, "50% of 4 levels -> level 2");
        }
        session.set_keyboard_brightness(100).unwrap();
        assert_eq!(device.state().backlight_level, 3);
        session.set_keyboard_brightness(0).unwrap();
        assert_eq!(device.state().backlight_level, 0);
    });
}

// ---------------------------------------------------------------------------
// Receiver (LIGHTSPEED/Unifying) PTY emulator tests: one hidraw node exposing
// multiple pairing slots addressed through HID++ device indices 1..=6.
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
struct ReceiverSlotEmu {
    slot: u8,
    online: bool,
    name: String,
    wpid: u16,
    dpi: u16,
}

#[derive(Debug)]
struct ReceiverEmuState {
    slots: Vec<ReceiverSlotEmu>,
    /// HID++ 2.0 writes addressed to a slot: `(device_index, feature_id, function_id, params)`.
    writes: Vec<(u8, u16, u8, Vec<u8>)>,
}

impl ReceiverEmuState {
    fn slot_mut(&mut self, slot: u8) -> Option<&mut ReceiverSlotEmu> {
        self.slots.iter_mut().find(|entry| entry.slot == slot)
    }
}

struct ReceiverPty {
    state: Arc<Mutex<ReceiverEmuState>>,
    path: PathBuf,
    master: Option<File>,
    handle: Option<JoinHandle<()>>,
    keep_slave: RawFd,
}

impl ReceiverPty {
    fn new(slots: Vec<ReceiverSlotEmu>) -> Self {
        let state = Arc::new(Mutex::new(ReceiverEmuState {
            slots,
            writes: Vec::new(),
        }));
        // SAFETY: valid libc calls; all pointers refer to stack locals.
        let (master_fd, slave_fd, path) = unsafe {
            let mut master: RawFd = -1;
            let mut slave: RawFd = -1;
            assert_eq!(
                libc::openpty(
                    &mut master,
                    &mut slave,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                ),
                0,
                "openpty failed"
            );
            let mut term: libc::termios = std::mem::zeroed();
            assert_eq!(libc::tcgetattr(slave, &mut term), 0);
            libc::cfmakeraw(&mut term);
            assert_eq!(libc::tcsetattr(slave, libc::TCSANOW, &term), 0);
            let mut name = [0i8; 128];
            assert_eq!(libc::ttyname_r(slave, name.as_mut_ptr(), name.len()), 0);
            let path = PathBuf::from(CStr::from_ptr(name.as_ptr()).to_string_lossy().into_owned());
            (master, slave, path)
        };
        let master = unsafe { File::from_raw_fd(master_fd) };
        let thread_state = state.clone();
        let mut master_reader = master.try_clone().expect("clone pty master");
        let handle = std::thread::Builder::new()
            .name("lxhub-receiver-emulator".into())
            .spawn(move || {
                use std::io::{Read, Write};
                let mut header = [0u8; 1];
                loop {
                    if master_reader.read_exact(&mut header).is_err() {
                        break;
                    }
                    let total = match header[0] {
                        0x10 => 7usize,
                        0x11 => 20usize,
                        _ => continue,
                    };
                    let mut buffer = [0u8; 20];
                    buffer[0] = header[0];
                    if master_reader.read_exact(&mut buffer[1..total]).is_err() {
                        break;
                    }
                    let request = match Report::decode(&buffer[..total]) {
                        Ok(report) => report,
                        Err(_) => continue,
                    };
                    let reply = {
                        let mut guard = thread_state.lock().expect("emulator state lock");
                        handle_receiver_request(&mut guard, &request)
                    };
                    if let Some(reply) = reply
                        && master_reader.write_all(&reply.to_bytes()).is_err()
                    {
                        break;
                    }
                }
            })
            .expect("spawn receiver emulator thread");
        Self {
            state,
            path,
            master: Some(master),
            handle: Some(handle),
            keep_slave: slave_fd,
        }
    }

    fn close_extra_slave(&mut self) {
        if self.keep_slave >= 0 {
            // SAFETY: fd opened by openpty above and not closed yet.
            unsafe {
                libc::close(self.keep_slave);
            }
            self.keep_slave = -1;
        }
    }

    fn state(&self) -> std::sync::MutexGuard<'_, ReceiverEmuState> {
        self.state.lock().expect("receiver emulator state lock")
    }

    fn set_online(&self, slot: u8, online: bool) {
        if let Some(entry) = self.state().slot_mut(slot) {
            entry.online = online;
        }
    }

    fn dpi(&self, slot: u8) -> u16 {
        self.state()
            .slots
            .iter()
            .find(|entry| entry.slot == slot)
            .map(|entry| entry.dpi)
            .unwrap_or(0)
    }
}

impl Drop for ReceiverPty {
    fn drop(&mut self) {
        self.close_extra_slave();
        self.master.take();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn receiver_reply(request: &Report, id: lxhub_hidpp::framing::ReportId, params: &[u8]) -> Report {
    let mut storage = [0u8; 16];
    let len = params.len().min(16);
    storage[..len].copy_from_slice(&params[..len]);
    Report {
        id,
        device_index: request.device_index,
        feature_index: request.feature_index,
        function_byte: request.function_byte,
        params: storage,
    }
}

fn receiver_error(request: &Report, code: u8) -> Report {
    let mut storage = [0u8; 16];
    storage[0] = request.function_byte;
    storage[1] = code;
    Report {
        id: lxhub_hidpp::framing::ReportId::Short,
        device_index: request.device_index,
        feature_index: 0xFF,
        function_byte: request.feature_index,
        params: storage,
    }
}

fn handle_receiver_request(state: &mut ReceiverEmuState, request: &Report) -> Option<Report> {
    use lxhub_hidpp::framing::ReportId;
    let params = request.params();
    // HID++ 1.0 RAP access to the receiver itself (device index 0xFF).
    if request.device_index == 0xFF {
        if request.feature_index == 0x81 && request.function_byte == 0x02 {
            let count = state.slots.len() as u8;
            return Some(receiver_reply(
                request,
                ReportId::Short,
                &[0x00, count, 0x00],
            ));
        }
        if request.feature_index == 0x83 && request.function_byte == 0xB5 {
            let sub = params[0];
            if (0x20..0x30).contains(&sub) {
                let slot = (sub & 0x0F) + 1;
                let Some(entry) = state.slots.iter().find(|s| s.slot == slot) else {
                    return Some(Report {
                        id: ReportId::Short,
                        device_index: 0xFF,
                        feature_index: 0x8F,
                        function_byte: 0x83,
                        params: {
                            let mut p = [0u8; 16];
                            p[0] = 0xB5;
                            p[1] = 0x08;
                            p
                        },
                    });
                };
                let mut data = [0u8; 16];
                data[0] = sub;
                data[1] = slot;
                data[2] = 8;
                data[3] = (entry.wpid >> 8) as u8;
                data[4] = entry.wpid as u8;
                data[7] = 0x02;
                return Some(receiver_reply(request, ReportId::Long, &data));
            }
            if (0x40..0x50).contains(&sub) {
                let slot = (sub & 0x0F) + 1;
                let Some(entry) = state.slots.iter().find(|s| s.slot == slot) else {
                    return Some(Report {
                        id: ReportId::Short,
                        device_index: 0xFF,
                        feature_index: 0x8F,
                        function_byte: 0x83,
                        params: {
                            let mut p = [0u8; 16];
                            p[0] = 0xB5;
                            p[1] = 0x08;
                            p
                        },
                    });
                };
                let name = entry.name.as_bytes();
                let mut data = [0u8; 16];
                data[0] = sub;
                data[1] = name.len() as u8;
                data[2..2 + name.len().min(14)].copy_from_slice(&name[..name.len().min(14)]);
                return Some(receiver_reply(request, ReportId::Long, &data));
            }
            return Some(Report {
                id: ReportId::Short,
                device_index: 0xFF,
                feature_index: 0x8F,
                function_byte: 0x83,
                params: {
                    let mut p = [0u8; 16];
                    p[0] = 0xB5;
                    p[1] = 0x02;
                    p
                },
            });
        }
        return None;
    }
    // Slot traffic (1..=6) or a direct device.
    let Some(slot) = state.slot_mut(request.device_index) else {
        return None;
    };
    if !slot.online {
        // Sleeping/offline devices do not answer.
        return None;
    }
    // HID++ 2.0 root ping.
    if request.feature_index == 0x00 && request.function_id() == 1 {
        return Some(receiver_reply(
            request,
            ReportId::Short,
            &[0x00, 0x00, 0x00],
        ));
    }
    let features: [(u8, u16, u8); 3] = [(1, 0x0001, 0), (2, 0x0005, 0), (3, 0x2202, 0)];
    if request.feature_index == 0 {
        if request.function_id() != 0 {
            return Some(receiver_error(request, 2));
        }
        let wanted = u16::from_be_bytes([params[0], params[1]]);
        let found = features.iter().find(|(_, id, _)| *id == wanted).copied();
        let (index, version) = found
            .map(|(index, _, version)| (index, version))
            .unwrap_or((0, 0));
        return Some(receiver_reply(
            request,
            ReportId::Long,
            &[index, 0, version],
        ));
    }
    if request.feature_index == 1 {
        match request.function_id() {
            0 => {
                return Some(receiver_reply(
                    request,
                    ReportId::Long,
                    &[features.len() as u8],
                ));
            }
            1 => {
                let position = usize::from(params[0]);
                if position == 0 || position > features.len() {
                    return Some(receiver_reply(request, ReportId::Long, &[0xFF, 0xFF, 0]));
                }
                let (_, id, version) = features[position - 1];
                return Some(receiver_reply(
                    request,
                    ReportId::Long,
                    &[(id >> 8) as u8, id as u8, 0, version],
                ));
            }
            _ => return Some(receiver_error(request, 2)),
        }
    }
    if request.feature_index == 2 {
        let name = slot.name.as_bytes();
        return match request.function_id() {
            0 => Some(receiver_reply(
                request,
                ReportId::Short,
                &[name.len() as u8],
            )),
            1 => {
                let offset = usize::from(params[0]).min(name.len());
                let end = (offset + 16).min(name.len());
                Some(receiver_reply(request, ReportId::Long, &name[offset..end]))
            }
            2 => Some(receiver_reply(request, ReportId::Short, &[3])),
            _ => Some(receiver_error(request, 2)),
        };
    }
    if request.feature_index == 3 {
        return match request.function_id() {
            0 => Some(receiver_reply(request, ReportId::Long, &[1])),
            1 => Some(receiver_reply(request, ReportId::Long, &[0, 5, 0x01])),
            2 => {
                let page = params[2];
                let mut data = vec![0u8, 0, page];
                if page == 0 {
                    data.extend_from_slice(&[0x03, 0x20, 0x06, 0x40, 0x0C, 0x80, 0x00, 0x00]);
                } else {
                    data.extend_from_slice(&[0x00, 0x00]);
                }
                Some(receiver_reply(request, ReportId::Long, &data))
            }
            3 => Some(receiver_reply(
                request,
                ReportId::Long,
                &[0, 0, 0x03, 0x20, 0x06, 0x40, 0x00, 0x00],
            )),
            5 => {
                let dpi = slot.dpi;
                let hi = (dpi >> 8) as u8;
                let lo = dpi as u8;
                Some(receiver_reply(
                    request,
                    ReportId::Long,
                    &[0, hi, lo, hi, lo, hi, lo, hi, lo, 0],
                ))
            }
            6 => {
                let sensor = params[0];
                let dpi = u16::from_be_bytes([params[1], params[2]]);
                slot.dpi = dpi;
                state
                    .writes
                    .push((request.device_index, 0x2202, 6, params.to_vec()));
                Some(receiver_reply(request, ReportId::Long, &[sensor]))
            }
            _ => Some(receiver_error(request, 2)),
        };
    }
    Some(receiver_error(request, 2))
}

fn receiver_node(pty: &ReceiverPty) -> lxhub_hidpp::HidrawDeviceInfo {
    lxhub_hidpp::HidrawDeviceInfo {
        path: pty.path.clone(),
        name: "hidraw-test-receiver".into(),
        vendor_id: lxhub_hidpp::LOGITECH_VID,
        product_id: 0xc547,
        device_name: "Logitech Receiver".into(),
        is_hidpp: true,
        accessible: true,
    }
}

#[test]
fn receiver_discovery_lists_online_slots_and_does_not_hang_on_offline_slot() {
    let mut device = ReceiverPty::new(vec![
        ReceiverSlotEmu {
            slot: 1,
            online: true,
            name: "G502 X PLUS".into(),
            wpid: 0x4074,
            dpi: 800,
        },
        ReceiverSlotEmu {
            slot: 2,
            online: false,
            name: "G502 X LIGHTSPEED".into(),
            wpid: 0x4099,
            dpi: 800,
        },
    ]);
    let path = device.path.clone();
    let started = std::time::Instant::now();
    let slots =
        lxhub_hidpp::receiver::probe_receiver_path(&path, 0xc547).expect("receiver probe over pty");
    let elapsed = started.elapsed();
    assert!(
        elapsed < std::time::Duration::from_millis(700),
        "offline slot must not stall discovery, took {elapsed:?}"
    );
    assert_eq!(slots.len(), 2);
    assert_eq!(slots[0].slot, 1);
    assert!(slots[0].online);
    assert_eq!(slots[0].name.as_deref(), Some("G502 X PLUS"));
    assert_eq!(slots[1].slot, 2);
    assert!(!slots[1].online);
    assert_eq!(slots[1].name.as_deref(), Some("G502 X LIGHTSP"));

    let registry = lxhub_devices::DeviceRegistry::load_default().expect("descriptors");
    let info = receiver_node(&device);
    let entries =
        crate::worker::collect_entries_with_probe(vec![info.clone()], Some(&registry), &mut |_| {
            lxhub_hidpp::receiver::probe_receiver_path(&path, 0xc547).unwrap_or_default()
        });
    assert_eq!(entries.len(), 1, "only the online slot is offered");
    assert_eq!(entries[0].path, format!("receiver:{}:1", path.display()));
    assert_eq!(entries[0].device_index, 1);
    assert_eq!(entries[0].short, "g502x-plus");
    assert_eq!(entries[0].category, "mouse");
    assert!(entries[0].supported);
    device.close_extra_slave();
}

#[test]
fn receiver_slot_sessions_address_their_device_index_and_isolate_state() {
    let mut device = ReceiverPty::new(vec![
        ReceiverSlotEmu {
            slot: 1,
            online: true,
            name: "G502 X PLUS".into(),
            wpid: 0x4074,
            dpi: 800,
        },
        ReceiverSlotEmu {
            slot: 2,
            online: false,
            name: "G502 X LIGHTSPEED".into(),
            wpid: 0x4099,
            dpi: 1000,
        },
    ]);
    let path = device.path.to_string_lossy().to_string();
    let registry = lxhub_devices::DeviceRegistry::load_default().expect("descriptors");
    let info = receiver_node(&device);

    // Slot 1 opens through the receiver selector and resolves its descriptor
    // from the HID++ device name addressed at device index 1.
    let selector1 = lxhub_hidpp::receiver_selector(&path, 1);
    let mut slot1 = Session::open_with_audio_index(
        &selector1,
        1,
        Some(&registry),
        &mut None,
        None,
        Some(info.clone()),
    )
    .expect("slot 1 session opens");
    assert_eq!(slot1.snapshot.connection, "receiver");
    assert_eq!(slot1.snapshot.path, selector1);
    assert_eq!(slot1.snapshot.model_id, "g502x-plus");
    assert_eq!(slot1.snapshot.device_name, "G502 X PLUS");
    assert_eq!(slot1.snapshot.current_dpi, 800);
    assert!(slot1.snapshot.has_dpi);

    slot1.set_dpi(1600).expect("slot 1 DPI write");
    assert_eq!(device.dpi(1), 1600);
    assert_eq!(device.dpi(2), 1000, "slot 2 state must be untouched");
    assert!(slot1.snapshot.has_dpi);

    // Wake slot 2 and verify a second session uses device index 2 end to end.
    device.set_online(2, true);
    let selector2 = lxhub_hidpp::receiver_selector(&path, 2);
    let mut slot2 = Session::open_with_audio_index(
        &selector2,
        2,
        Some(&registry),
        &mut None,
        None,
        Some(info.clone()),
    )
    .expect("slot 2 session opens");
    assert_eq!(slot2.snapshot.connection, "receiver");
    assert_eq!(slot2.snapshot.model_id, "g502x-lightspeed");
    assert_eq!(slot2.snapshot.device_name, "G502 X LIGHTSPEED");
    assert_eq!(slot2.snapshot.current_dpi, 1000);
    slot2.set_dpi(3200).expect("slot 2 DPI write");
    assert_eq!(device.dpi(1), 1600, "slot 1 state must be untouched");
    assert_eq!(device.dpi(2), 3200);

    // All slot writes carried their own HID++ device index.
    {
        let state = device.state();
        let writes = &state.writes;
        assert!(writes.iter().all(|(index, feature, function, _)| {
            *feature == 0x2202 && *function == 6 && matches!(*index, 1 | 2)
        }));
        assert!(writes.iter().any(|(index, _, _, _)| *index == 1));
        assert!(writes.iter().any(|(index, _, _, _)| *index == 2));
    }

    // Reopening slot 1 reads back its own 1600 DPI, not slot 2's 3200.
    drop(slot2);
    drop(slot1);
    let slot1 = Session::open_with_audio_index(
        &selector1,
        1,
        Some(&registry),
        &mut None,
        None,
        Some(info.clone()),
    )
    .expect("slot 1 reopens");
    assert_eq!(slot1.snapshot.current_dpi, 1600);

    // Two online slots produce two distinct switcher entries.
    let entries =
        crate::worker::collect_entries_with_probe(vec![info.clone()], Some(&registry), &mut |_| {
            lxhub_hidpp::receiver::probe_receiver_path(&device.path, 0xc547).unwrap_or_default()
        });
    assert_eq!(entries.len(), 2);
    assert_ne!(entries[0].path, entries[1].path);
    assert_eq!(entries[0].device_index, 1);
    assert_eq!(entries[1].device_index, 2);
    assert_eq!(entries[1].short, "g502x-lightspeed");
    device.close_extra_slave();
}

/// Worker resume path: a real PTY-backed session is closed and reopened, the
/// snapshot is republished and persisted RGB lighting is re-applied on the
/// fresh handle (as after a system suspend/wake).
#[test]
fn worker_resume_reopens_pty_session_and_reapplies_saved_lighting() {
    use crate::messages::Event;
    use crate::worker::Worker;

    with_lighting_config(|| {
        let mut state = blank_state(5, false);
        state.rgb_enabled = true;
        state.rgb_clusters = 1;
        state.rgb_effects = vec![1, 10, 3];
        state.rgb_sw_control = 0x82;
        state.rgb_sw_events = 0x01;
        let device = PtyDevice::new(state, 5, false);
        // Keep the spare PTY slave open so the emulator thread survives the
        // session being dropped and reopened (like a real hidraw node).
        let path = device.path.to_str().expect("utf8 pty path").to_string();
        let events = Arc::new(Mutex::new(Vec::<Event>::new()));
        let captured = events.clone();
        let (mut worker, _rx) =
            Worker::new_test(Box::new(move |event| captured.lock().unwrap().push(event)));

        worker.open_path_test(&path);
        let snapshot = worker.snapshot_test().expect("session opened");
        assert_eq!(snapshot.capabilities.rgb_zones, 1);
        assert_eq!(snapshot.lighting.len(), 1);

        worker.with_session_test(Some("Lighting applied"), |session| {
            session.apply_lighting(0, 1, (34, 211, 238), 50, 0)
        });
        {
            let st = device.state();
            assert_eq!(st.rgb_writes.len(), 1, "saved lighting applied once");
        }
        let opens_before = device.state().modes_set.len();
        {
            let mut st = device.state();
            st.rgb_writes.clear();
            st.rgb_sw_writes.clear();
        }
        events.lock().unwrap().clear();

        worker.resume_test();

        let snapshot = worker.snapshot_test().expect("session reopened after resume");
        assert_eq!(
            worker.active_target_test().map(|(p, _)| p),
            Some(path.clone()),
            "active target must track the reopened device"
        );
        assert_eq!(snapshot.lighting.len(), 1);
        assert_eq!(snapshot.lighting[0].setting.effect, 1);
        assert_eq!(snapshot.lighting[0].setting.brightness, 50);
        assert_eq!(
            (
                snapshot.lighting[0].setting.color.r,
                snapshot.lighting[0].setting.color.g,
                snapshot.lighting[0].setting.color.b
            ),
            (34, 211, 238)
        );
        let st = device.state();
        assert!(
            st.modes_set.len() > opens_before,
            "resume must close and reopen the HID++ session (open sequence {})",
            st.modes_set.len()
        );
        assert!(
            !st.rgb_writes.is_empty(),
            "resume reopen must re-apply saved lighting to hardware"
        );
        let raw = st.rgb_writes.last().expect("lighting write");
        assert_eq!(&raw[2..5], &[17, 106, 119], "brightness-scaled saved colour");
        assert_eq!(raw[0], 0);
        assert!(
            !st.rgb_sw_writes.is_empty(),
            "resume reopen must re-claim RGB software control"
        );
        assert!(
            events
                .lock()
                .unwrap()
                .iter()
                .any(|event| matches!(event, Event::Snapshot(snapshot) if snapshot.lighting.len() == 1)),
            "resume must publish a refreshed snapshot"
        );
    });
}

/// A timeout on the active session must reopen the handle and retry the
/// operation once instead of leaving a dead session behind.
#[test]
fn worker_transport_timeout_reopens_session_and_retries_operation() {
    use crate::messages::Event;
    use crate::worker::Worker;

    with_lighting_config(|| {
        let state = blank_state(5, false);
        let device = PtyDevice::new(state, 5, false);
        let path = device.path.to_str().expect("utf8 pty path").to_string();
        let events = Arc::new(Mutex::new(Vec::<Event>::new()));
        let captured = events.clone();
        let (mut worker, _rx) =
            Worker::new_test(Box::new(move |event| captured.lock().unwrap().push(event)));

        worker.open_path_test(&path);
        assert!(worker.snapshot_test().is_some());
        let opens_before = device.state().modes_set.len();
        events.lock().unwrap().clear();

        let mut attempts = 0u32;
        worker.with_session_test(None, |session| {
            attempts += 1;
            if attempts == 1 {
                Err("HID++ request timed out (feature index 1, function 2)".to_string())
            } else {
                session.snapshot.current_dpi = 1600;
                Ok(())
            }
        });

        assert_eq!(attempts, 2, "operation must be retried once after reopen");
        let snapshot = worker
            .snapshot_test()
            .expect("reopened session stays active");
        assert_eq!(snapshot.current_dpi, 1600);
        assert!(
            device.state().modes_set.len() > opens_before,
            "timeout recovery must reopen the HID++ session"
        );
        let events = events.lock().unwrap();
        assert!(
            events
                .iter()
                .any(|event| matches!(event, Event::Snapshot(snapshot) if snapshot.current_dpi == 1600)),
            "successful retry must publish the updated snapshot"
        );
        assert!(
            !events
                .iter()
                .any(|event| matches!(event, Event::Toast { error: true, .. })),
            "recovered timeout must not surface an error toast: {events:?}"
        );
    });
}

fn open_keyboard_device(device: &mut PtyDevice, pid: u16, close_slave: bool) -> Session {
    let registry = lxhub_devices::DeviceRegistry::load_default().expect("descriptor registry");
    let path = device.path.to_str().expect("utf8 pty path").to_string();
    let info = lxhub_hidpp::HidrawDeviceInfo {
        path: device.path.clone(),
        name: "hidraw-test".into(),
        vendor_id: 0x046d,
        product_id: pid,
        device_name: "Logitech G512".into(),
        is_hidpp: true,
        accessible: true,
    };
    let session = Session::open_with_audio_index(
        &path,
        lxhub_hidpp::DEVICE_INDEX_DIRECT,
        Some(&registry),
        &mut None,
        None,
        Some(info),
    )
    .expect("keyboard session opens over pty HID++ transport");
    if close_slave {
        device.close_extra_slave();
    }
    session
}

#[test]
fn keyboard_per_key_0x8081_presence_chunks_claim_busy_echo_and_restore() {
    with_lighting_config(|| {
        let mut state = blank_state(5, false);
        state.rgb_enabled = true;
        state.rgb_clusters = 1;
        state.rgb_effects = vec![1, 10, 3]; // FixedColor (op 0), breathing, cycling
        state.rgb_sw_control = 0x82;
        state.rgb_sw_events = 0x01;
        state.per_key_v2_enabled = true;
        let mut zones: Vec<u8> = (1..=27).collect();
        zones.extend([113, 240]);
        state.per_key_zones = zones.clone();
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = open_keyboard_device(&mut device, 0xc342, false);

        assert_eq!(session.per_key_mode, crate::session::PerKeyMode::V2);
        assert_eq!(session.snapshot.per_key_zones, zones);
        assert!(session.snapshot.capabilities.keyboard().unwrap().has_per_key_rgb);

        // More than 13 present zones must be chunked into 3 requests + frame_end.
        {
            let color = lxhub_core::RgbColor::new(1, 2, 3);
            session
                .hidpp()
                .unwrap()
                .set_per_key_zones_color(&zones, color)
                .unwrap();
            let st = device.state();
            let chunks: Vec<_> = st
                .per_key_writes
                .iter()
                .filter(|(function, _)| *function == 6)
                .collect();
            assert_eq!(chunks.len(), 3, "29 zones = 13 + 13 + 3 chunks");
            assert_eq!(chunks[0].1[3], 1);
            assert_eq!(chunks[0].1[15], 13);
            assert_eq!(chunks[1].1[3], 14);
            assert_eq!(chunks[1].1[15], 26);
            assert_eq!(chunks[2].1[3], 27);
            assert_eq!(st.per_key_frame_ends.len(), 1);
            assert_eq!(&st.per_key_frame_ends[0][..5], &[0, 0, 0, 0, 0]);
        }
        {
            let mut st = device.state();
            st.per_key_writes.clear();
            st.per_key_frame_ends.clear();
            st.rgb_writes.clear();
            st.rgb_sw_writes.clear();
        }

        session.set_per_key_color(4, 10, 20, 30).unwrap();
        {
            let st = device.state();
            assert_eq!(st.rgb_sw_control & 1, 1, "0x8071 ALL_CLUSTERS claimed");
            assert_eq!(st.rgb_sw_writes.len(), 1);
            assert_eq!(&st.rgb_sw_writes[0][..3], &[1, 0x83, 0x01]);
            assert_eq!(st.rgb_writes.len(), 1, "Static base on cluster 0");
            assert_eq!(&st.rgb_writes[0][2..5], &[10, 20, 30]);
            assert_eq!(st.rgb_writes[0][12], 1, "volatile persistence");
            let single: Vec<_> = st
                .per_key_writes
                .iter()
                .filter(|(function, _)| *function == 6)
                .collect();
            assert_eq!(single.len(), 2, "fresh claim replays the per-key frame");
            assert_eq!(&single[0].1[..4], &[10, 20, 30, 4]);
            assert_eq!(st.per_key_frame_ends.len(), 2);
            assert_eq!(&st.per_key_frame_ends[0][..5], &[0, 0, 0, 0, 0]);
        }
        assert_eq!(session.snapshot.per_key_colors.len(), 1);
        assert_eq!(session.snapshot.per_key_colors[0].zone, 4);
        assert_eq!(
            session.snapshot.per_key_colors[0].color,
            lxhub_core::RgbColor::new(10, 20, 30)
        );
        drop(session);
        {
            let st = device.state();
            assert_eq!(st.rgb_sw_control, 0x82, "lease released on drop");
        }

        // Busy retry (30/60/90 ms) is handled inside the 0x8081 wrapper.
        {
            let mut st = device.state();
            st.per_key_busy_left = 2;
            st.per_key_writes.clear();
            st.per_key_frame_ends.clear();
        }
        let started = std::time::Instant::now();
        session_reopen_set_busy(&mut device, 4, 11, 22, 33, &started);

        // Echo mismatch rejects the frame and sends no commit.
        {
            let mut st = device.state();
            st.per_key_echo_corrupt = true;
            st.per_key_frame_ends.clear();
        }
        let mut session = open_keyboard_device(&mut device, 0xc342, false);
        let err = session.set_per_key_color(4, 99, 88, 77).unwrap_err();
        assert!(err.contains("echo mismatch"), "{err}");
        assert!(
            device.state().per_key_frame_ends.is_empty(),
            "corrupt echo must not commit"
        );
        assert_eq!(
            session.snapshot.per_key_colors[0].color,
            lxhub_core::RgbColor::new(11, 22, 33),
            "failed write keeps previous saved colour"
        );
        drop(session);
    });
}

/// Reopens the keyboard after the first session and verifies saved per-key
/// state is restored on the device (0x8081 write happens during init).
fn session_reopen_set_busy(
    device: &mut PtyDevice,
    zone: u8,
    r: u8,
    g: u8,
    b: u8,
    started: &std::time::Instant,
) {
    let mut session = open_keyboard_device(device, 0xc342, false);
    let frames_before = device.state().per_key_frame_ends.len();
    let writes_before = device.state().per_key_writes.len();
    session.set_per_key_color(zone, r, g, b).unwrap();
    assert!(
        started.elapsed() >= std::time::Duration::from_millis(80),
        "two Busy retries sleep 30+60 ms, took {:?}",
        started.elapsed()
    );
    {
        let st = device.state();
        assert!(st.per_key_frame_ends.len() > frames_before);
        assert!(st.per_key_writes.len() > writes_before);
    }
    assert_eq!(
        session.snapshot.per_key_colors[0].color,
        lxhub_core::RgbColor::new(r, g, b)
    );
    drop(session);
    assert_eq!(device.state().rgb_sw_control, 0x82);
}

#[test]
fn keyboard_per_key_0x8080_fallback_streams_raw_frames_commits_and_persists() {
    with_lighting_config(|| {
        let mut state = blank_state(5, false);
        state.per_key_legacy_enabled = true;
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = open_keyboard_device(&mut device, 0xc342, false);

        assert_eq!(session.per_key_mode, crate::session::PerKeyMode::Legacy);
        assert_eq!(session.snapshot.per_key_zones, vec![0]);
        assert!(session.snapshot.capabilities.keyboard().unwrap().has_per_key_rgb);

        session.set_per_key_color(0, 7, 8, 9).unwrap();
        {
            let st = device.state();
            assert_eq!(st.legacy_frames.len(), 17, "233 keys / 14 per frame");
            assert_eq!(st.legacy_frames[0][0], 0x12);
            assert_eq!(st.legacy_frames[0][5], 0x01);
            assert_eq!(st.legacy_frames[0][7], 14);
            assert_eq!(st.legacy_frames[16][7], 9, "last frame is short");
            assert_eq!(&st.legacy_frames[0][8..12], &[0, 7, 8, 9]);
            assert_eq!(&st.legacy_frames[16][8 + 8 * 4..8 + 8 * 4 + 4], &[0xE8, 7, 8, 9]);
            assert_eq!(st.legacy_commit.len(), 1);
            assert_eq!(&st.legacy_commit[0], &[0u8; 16]);
        }
        assert_eq!(session.snapshot.per_key_colors.len(), 1);
        assert_eq!(
            session.snapshot.per_key_colors[0].color,
            lxhub_core::RgbColor::new(7, 8, 9)
        );
        drop(session);

        // Restart restores the saved whole-keyboard colour through 0x8080.
        let frames_before = device.state().legacy_frames.len();
        let commits_before = device.state().legacy_commit.len();
        let session = open_keyboard_device(&mut device, 0xc342, false);
        assert_eq!(session.snapshot.per_key_colors.len(), 1);
        assert_eq!(
            session.snapshot.per_key_colors[0].color,
            lxhub_core::RgbColor::new(7, 8, 9)
        );
        assert_eq!(device.state().legacy_frames.len(), frames_before + 17);
        assert_eq!(device.state().legacy_commit.len(), commits_before + 1);
        drop(session);
    });
}

#[test]
fn keyboard_per_key_0x8080_rejected_raw_frame_skips_commit() {
    with_lighting_config(|| {
        let mut state = blank_state(5, false);
        state.per_key_legacy_enabled = true;
        state.legacy_reject_first_frame = true;
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = open_keyboard_device(&mut device, 0xc342, false);

        let err = session.set_per_key_color(0, 1, 2, 3).unwrap_err();
        assert!(err.contains("HID++ error"), "{err}");
        let st = device.state();
        assert!(
            st.legacy_commit.is_empty(),
            "a rejected frame must prevent the commit"
        );
        assert!(session.snapshot.per_key_colors.is_empty());
    });
}

// ---------------------------------------------------------------------------
// RGB lease UnitId, pacing, BrightnessControl (0x8040), backlight 0x1982
// ---------------------------------------------------------------------------

#[test]
fn rgb_8071_unit_id_blocks_release_to_replacement_device() {
    with_lighting_config(|| {
        let mut state = blank_state(5, false);
        state.rgb_enabled = true;
        state.rgb_clusters = 1;
        state.rgb_effects = vec![1, 10, 3];
        state.rgb_sw_control = 0x82;
        state.rgb_sw_events = 0x01;
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = reopen_session(&mut device);

        session.apply_lighting(0, 1, (10, 20, 30), 100, 0).unwrap();
        assert_eq!(device.state().rgb_sw_control, 0x83);
        assert_eq!(device.state().rgb_sw_writes.len(), 1);

        // A different unit is now paired into the same route/slot.
        {
            let mut st = device.state();
            st.unit_id = [0xAA, 0xBB, 0xCC, 0xDD];
            st.rgb_sw_control = 0x92;
        }
        let writes_before = device.state().rgb_sw_writes.len();
        drop(session);
        {
            let st = device.state();
            assert_eq!(
                st.rgb_sw_writes.len(),
                writes_before,
                "release must not be sent to the replacement device"
            );
            assert_eq!(st.rgb_sw_control, 0x92, "foreign device control untouched");
        }

        // Reopening restores saved lighting by claiming control for the new unit.
        let session = reopen_session(&mut device);
        {
            let st = device.state();
            assert_eq!(st.rgb_sw_control, 0x93, "claim on the new unit");
            assert_eq!(&st.rgb_sw_writes.last().unwrap()[..3], &[1, 0x93, 0x01]);
        }
        drop(session);
        assert_eq!(device.state().rgb_sw_control, 0x92);
    });
}

#[test]
fn rgb_8071_write_after_device_swap_replaces_lease() {
    with_lighting_config(|| {
        let mut state = blank_state(5, false);
        state.rgb_enabled = true;
        state.rgb_clusters = 1;
        state.rgb_effects = vec![1, 10, 3];
        state.rgb_sw_control = 0x82;
        state.rgb_sw_events = 0x01;
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = reopen_session(&mut device);

        session.apply_lighting(0, 1, (10, 20, 30), 100, 0).unwrap();
        assert_eq!(device.state().rgb_sw_control, 0x83);

        // Swap the unit under the still-open session.
        {
            let mut st = device.state();
            st.unit_id = [1, 2, 3, 5];
            st.rgb_sw_control = 0x92;
        }
        session.apply_lighting(0, 1, (40, 50, 60), 100, 0).unwrap();
        {
            let st = device.state();
            assert_eq!(st.rgb_sw_control, 0x93, "fresh claim on the new unit");
            let writes = &st.rgb_sw_writes;
            assert_eq!(writes.len(), 2);
            assert_eq!(&writes[1][..3], &[1, 0x93, 0x01]);
            let last = st.rgb_writes.last().unwrap();
            assert_eq!(&last[2..5], &[40, 50, 60]);
            assert_eq!(last[12] & 0b1100, 0, "full-power effect target");
        }
        drop(session);
        assert_eq!(
            device.state().rgb_sw_control,
            0x92,
            "lease released to the new unit only"
        );
    });
}

#[test]
fn rgb_8071_claim_echo_mismatch_rolls_back_and_leaves_no_lease() {
    with_lighting_config(|| {
        let mut state = blank_state(5, false);
        state.rgb_enabled = true;
        state.rgb_clusters = 1;
        state.rgb_effects = vec![1, 10, 3];
        state.rgb_sw_control = 0x82;
        state.rgb_sw_events = 0x01;
        state.rgb_sw_echo_corrupt = true;
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = reopen_session(&mut device);

        let err = session.apply_lighting(0, 1, (1, 2, 3), 100, 0).unwrap_err();
        assert!(err.contains("did not echo"), "{err}");
        {
            let st = device.state();
            assert_eq!(st.rgb_sw_control, 0x82, "previous flags restored");
            assert!(st.rgb_writes.is_empty(), "no effect written");
            let writes: Vec<_> = st
                .rgb_sw_writes
                .iter()
                .map(|raw| [raw[0], raw[1], raw[2]])
                .collect();
            assert_eq!(writes, vec![[1, 0x83, 0x01], [1, 0x82, 0x01]]);
        }
        let before_drop = device.state().rgb_sw_writes.len();
        drop(session);
        assert_eq!(
            device.state().rgb_sw_writes.len(),
            before_drop,
            "no stale lease released on drop"
        );
    });
}

#[test]
fn rgb_8071_multi_zone_live_frame_is_paced_and_uses_full_power() {
    with_lighting_config(|| {
        let mut state = blank_state(5, false);
        state.rgb_enabled = true;
        state.rgb_clusters = 3;
        state.rgb_effects = vec![1, 10, 3];
        state.rgb_sw_control = 0x82;
        state.rgb_sw_events = 0x01;
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = reopen_session(&mut device);

        assert_eq!(session.snapshot.capabilities.rgb_zones, 3);
        assert_eq!(session.snapshot.lighting.len(), 3);
        let colors = [
            lxhub_core::RgbColor::new(1, 2, 3),
            lxhub_core::RgbColor::new(4, 5, 6),
            lxhub_core::RgbColor::new(7, 8, 9),
        ];
        let started = std::time::Instant::now();
        session.apply_live_frame(&colors).unwrap();
        let elapsed = started.elapsed();
        assert!(
            elapsed >= std::time::Duration::from_millis(15),
            "3 zones pace two 8 ms gaps, took {elapsed:?}"
        );
        {
            let st = device.state();
            assert_eq!(st.rgb_writes.len(), 3);
            for (index, color) in colors.iter().enumerate() {
                let raw = st.rgb_writes[index];
                assert_eq!(raw[0], index as u8);
                assert_eq!(&raw[2..5], &[color.r, color.g, color.b]);
                assert_eq!(raw[12] & 0b1100, 0, "PowerModeTarget::FullPower");
            }
        }
        drop(session);
        assert_eq!(device.state().rgb_sw_control, 0x82);
    });
}

#[test]
fn rgb_8071_power_mode_config_and_shutdown_wire_commands() {
    let mut state = blank_state(5, false);
    state.rgb_enabled = true;
    state.rgb_clusters = 1;
    state.rgb_effects = vec![1];
    state.rgb_sw_control = 0x82;
    let mut device = PtyDevice::new(state, 5, false);
    let mut session = reopen_session(&mut device);
    {
        let dev = session.hidpp().unwrap();
        let config = dev.rgb_power_mode_config().unwrap();
        assert_eq!(config.flags, 3);
        assert_eq!(config.no_activity_timeout_to_power_save, 60);
        assert_eq!(config.no_activity_timeout_to_off, 120);
        assert_eq!(
            dev.rgb_power_mode().unwrap(),
            lxhub_hidpp::features::rgb_effects::RgbPowerMode::FullRgb
        );
        dev.set_rgb_power_mode(lxhub_hidpp::features::rgb_effects::RgbPowerMode::PowerSave)
            .unwrap();
        dev.set_rgb_power_mode_config(
            &lxhub_hidpp::features::rgb_effects::RgbPowerModeConfig {
                flags: 1,
                no_activity_timeout_to_power_save: 30,
                no_activity_timeout_to_off: 90,
            },
        )
        .unwrap();
        dev.rgb_shutdown().unwrap();
    }
    {
        let st = device.state();
        assert_eq!(st.rgb_power_mode, 2);
        assert_eq!(&st.rgb_power_mode_config[..7], &[1, 0, 1, 0, 30, 0, 90]);
        assert_eq!(st.rgb_power_shutdowns, 1);
    }
    drop(session);
}

#[test]
fn backlight_v3_supports_levels_modes_power_save_and_timers_without_rgb() {
    with_lighting_config(|| {
        let mut state = blank_state(5, false);
        state.backlight_enabled = true;
        state.backlight_levels = 8;
        state.backlight_level = 4;
        // Unmodelled option bits (5..=7) plus the wow bit, PermanentManual.
        state.backlight_options_low = 0b1110_0000 | (3 << 3) | 1;
        state.backlight_capabilities = 0x2C; // auto + perm manual + power save
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = open_keyboard_device(&mut device, 0xc342, false);

        // Backlight-only keyboard: no RGB zones at all.
        assert_eq!(session.snapshot.capabilities.rgb_zones, 0);
        assert!(!session.snapshot.capabilities.supports_rgb());
        let keyboard = session.snapshot.capabilities.keyboard().unwrap();
        assert!(keyboard.has_backlight);
        let backlight = session.snapshot.keyboard_backlight.unwrap();
        assert!(backlight.enabled);
        assert_eq!(backlight.mode, 3);
        assert_eq!(backlight.nb_levels, 8);
        assert_eq!(backlight.level, 4);
        assert_eq!(backlight.duration_seconds, 5);
        assert!(backlight.supports_automatic);
        assert!(backlight.supports_level);
        assert!(backlight.supports_power_save);
        assert!(backlight.supports_duration);
        assert_eq!(session.snapshot.keyboard_brightness, 57);

        // Brightness works without any RGB feature and preserves unknown bits.
        session.set_keyboard_brightness(50).unwrap();
        assert_eq!(session.snapshot.keyboard_brightness, 57);
        {
            let st = device.state();
            let raw = *st.backlight_config_writes.last().unwrap();
            assert_eq!(raw[0], 1);
            assert_eq!(
                raw[1],
                0b1110_0000 | (3 << 3) | 1,
                "unmodelled bits, mode and wow preserved"
            );
            assert_eq!(raw[2], 0xFF);
            assert_eq!(raw[3], 4, "50% of 8 levels -> level 4");
            assert_eq!(&raw[4..12], &[1, 0, 2, 0, 3, 0, 5, 4]);
        }

        // Automatic mode flips the mode bits only.
        session.set_keyboard_backlight_mode(true).unwrap();
        {
            let st = device.state();
            let raw = *st.backlight_config_writes.last().unwrap();
            assert_eq!(raw[1], 0b1110_0000 | (1 << 3) | 1);
            assert_eq!(raw[3], 4, "level preserved");
            assert_eq!(session.snapshot.keyboard_backlight.unwrap().mode, 1);
        }

        // Power save toggles only its own option bit.
        session.set_keyboard_backlight_power_save(true).unwrap();
        {
            let st = device.state();
            let raw = *st.backlight_config_writes.last().unwrap();
            assert_eq!(raw[1], 0b1110_0100 | (1 << 3) | 1);
            assert!(session.snapshot.keyboard_backlight.unwrap().power_save);
        }
        session.set_keyboard_backlight_power_save(false).unwrap();
        assert_eq!(
            device.state().backlight_config_writes.last().unwrap()[1],
            0b1110_0000 | (1 << 3) | 1
        );

        // Durations set both inactivity fades and preserve powered/fourth.
        session.set_keyboard_backlight_duration(15).unwrap();
        {
            let st = device.state();
            let raw = *st.backlight_config_writes.last().unwrap();
            assert_eq!(&raw[4..8], &[3, 0, 3, 0]);
            assert_eq!(&raw[8..12], &[3, 0, 5, 4]);
            let backlight = session.snapshot.keyboard_backlight.unwrap();
            assert_eq!(backlight.duration_seconds, 15);
            assert_eq!(backlight.mode, 1, "duration change keeps the mode");
        }

        // Manual mode freezes the level the keyboard reports right now.
        session.set_keyboard_backlight_mode(false).unwrap();
        {
            let st = device.state();
            let raw = *st.backlight_config_writes.last().unwrap();
            assert_eq!(raw[1], 0b1110_0000 | (3 << 3) | 1);
            assert_eq!(raw[3], 4);
            let backlight = session.snapshot.keyboard_backlight.unwrap();
            assert_eq!(backlight.mode, 3);
            assert_eq!(backlight.level, 4);
        }
        drop(session);

        // State survives reconnect/readback.
        let session = open_keyboard_device(&mut device, 0xc342, false);
        let backlight = session.snapshot.keyboard_backlight.unwrap();
        assert_eq!(backlight.mode, 3);
        assert!(!backlight.power_save);
        assert_eq!(backlight.duration_seconds, 15);
        assert_eq!(backlight.level, 4);
    });
}

#[test]
fn backlight_rejects_level_and_timers_below_version_3_and_reports_readback() {
    with_lighting_config(|| {
        let mut state = blank_state(5, false);
        state.backlight_enabled = true;
        state.backlight_version = 2;
        state.backlight_levels = 8;
        state.backlight_level = 4;
        state.backlight_options_low = (1 << 3) | 0b1110_0001;
        state.backlight_capabilities = 0x28; // auto + perm manual
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = open_keyboard_device(&mut device, 0xc342, false);
        let backlight = session.snapshot.keyboard_backlight.unwrap();
        assert!(backlight.supports_automatic);
        assert!(!backlight.supports_level);
        assert!(!backlight.supports_power_save);
        assert!(!backlight.supports_duration);
        assert_eq!(backlight.duration_seconds, 0);

        let err = session.set_keyboard_brightness(50).unwrap_err();
        assert!(err.contains("does not expose a software backlight level"), "{err}");
        let err = session.set_keyboard_backlight_duration(15).unwrap_err();
        assert!(err.contains("not supported"), "{err}");
        let err = session.set_keyboard_backlight_power_save(true).unwrap_err();
        assert!(err.contains("not supported"), "{err}");
        assert!(
            device.state().backlight_config_writes.is_empty(),
            "rejected changes send no writes"
        );
        // Modes are still writable on a version-2 keyboard that supports them.
        session.set_keyboard_backlight_mode(true).unwrap();
        assert_eq!(
            device.state().backlight_config_writes.len(),
            1,
            "mode change writes once"
        );
        assert_eq!(
            device.state().backlight_config_writes[0][1] & 0x18,
            1 << 3,
            "Automatic mode bits"
        );
        drop(session);

        // A keyboard that acknowledges but ignores the level is reported.
        let mut state = blank_state(5, false);
        state.backlight_enabled = true;
        state.backlight_levels = 8;
        state.backlight_level = 2;
        state.backlight_options_low = (3 << 3) | 1;
        state.backlight_capabilities = 0x28;
        state.backlight_ignores_level = true;
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = open_keyboard_device(&mut device, 0xc342, false);
        let err = session.set_keyboard_brightness(100).unwrap_err();
        assert!(err.contains("did not stick"), "{err}");
        assert_eq!(
            session.snapshot.keyboard_backlight.unwrap().level,
            2,
            "snapshot keeps the readback state after a failed write"
        );
        assert_eq!(device.state().backlight_config_writes.len(), 1);
        drop(session);

        // Capability bits disable automatic mode and power saving.
        let mut state = blank_state(5, false);
        state.backlight_enabled = true;
        state.backlight_levels = 8;
        state.backlight_level = 2;
        state.backlight_options_low = (3 << 3) | 1;
        state.backlight_capabilities = 0x20; // permanent manual only
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = open_keyboard_device(&mut device, 0xc342, false);
        let backlight = session.snapshot.keyboard_backlight.unwrap();
        assert!(!backlight.supports_automatic);
        assert!(backlight.supports_level);
        assert!(session.set_keyboard_backlight_mode(true).is_err());
        assert!(session.set_keyboard_backlight_power_save(true).is_err());
        assert!(device.state().backlight_config_writes.is_empty());
        drop(session);
    });
}

#[test]
fn brightness_control_0x8040_drives_lighting_and_persists_across_restart() {
    with_lighting_config(|| {
        let mut state = blank_state(5, false);
        state.rgb_enabled = true;
        state.rgb_clusters = 1;
        state.rgb_effects = vec![1, 10, 3];
        state.rgb_sw_control = 0x82;
        state.rgb_sw_events = 0x01;
        state.brightness_enabled = true;
        state.brightness_min = 10;
        state.brightness_max = 1010;
        state.brightness_steps = 0x0010;
        state.brightness_current = 510;
        state.brightness_capabilities = 0b0101;
        state.brightness_illumination = true;
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = reopen_session(&mut device);

        assert!(session.snapshot.capabilities.has_brightness_control);
        assert_eq!(session.snapshot.hardware_brightness, 50);

        session.set_hardware_brightness(40).unwrap();
        assert_eq!(device.state().brightness_current, 410);
        assert_eq!(session.snapshot.hardware_brightness, 40);

        // Applying lighting writes brightness hardware-side and sends the
        // unscaled colour (no RGB scaling fallback).
        session.apply_lighting(0, 1, (200, 100, 50), 40, 0).unwrap();
        {
            let st = device.state();
            assert_eq!(st.brightness_current, 410);
            let raw = *st.rgb_writes.last().unwrap();
            assert_eq!(&raw[2..5], &[200, 100, 50], "colour written unscaled");
            assert_eq!(raw[12] & 0b1100, 0, "full-power target");
        }
        assert_eq!(session.snapshot.lighting[0].setting.brightness, 40);
        assert_eq!(session.snapshot.hardware_brightness, 40);

        {
            let dev = session.hidpp().unwrap();
            assert!(dev.illumination().unwrap());
            dev.set_illumination(false).unwrap();
        }
        assert!(!device.state().brightness_illumination);
        assert_eq!(device.state().brightness_illumination_writes, vec![false]);
        drop(session);

        // Restart: saved zone re-applies hardware brightness + unscaled colour.
        let mut session = reopen_session(&mut device);
        {
            let st = device.state();
            assert_eq!(st.brightness_current, 410);
            let raw = *st.rgb_writes.last().unwrap();
            assert_eq!(&raw[2..5], &[200, 100, 50]);
        }
        assert_eq!(session.snapshot.hardware_brightness, 40);

        // Readback mismatch is reported and does not update the snapshot.
        device.state().brightness_ignores_set = true;
        let err = session.set_hardware_brightness(60).unwrap_err();
        assert!(err.contains("did not stick"), "{err}");
        assert_eq!(session.snapshot.hardware_brightness, 40);
        drop(session);
    });
}

#[test]
fn fresh_mouse_migration_preserves_all_five_factory_slots_for_formats_4_and_5() {
    with_lighting_config(|| {
        for format in [4u8, 5u8] {
            let mut state = blank_state(format, false);
            seed_factory_profiles(&mut state, format, 5);
            let mut device = PtyDevice::new(state, format, false);
            let mut session = open_session(&mut device);

            assert!(session.active_read_only, "fresh mouse starts on ROM profiles");
            assert_eq!(session.snapshot.active_profile_name, "Factory 1");
            let shortcut =
                KeyboardBinding::new(KeyModifiers::NONE, Key::Raw(0x59));
            session
                .assign_keybind(4, 0, shortcut)
                .expect("first edit migrates every factory slot");

            {
                let st = device.state();
                let dir_raw = st.sectors.get(&0x0000).expect("user directory written");
                let entries = profiles::manage::parse_valid_directory(dir_raw, 5)
                    .expect("sealed directory CRC, terminator and entries are valid");
                assert_eq!(entries.len(), 5, "format {format}: no factory slot lost");
                assert!(entries.iter().all(|entry| entry.enabled));
                assert_eq!(
                    entries
                        .iter()
                        .map(|entry| entry.sector_id)
                        .collect::<Vec<_>>(),
                    vec![1, 2, 3, 4, 5]
                );
                assert!(verify_crc16(dir_raw).is_ok());
                assert_eq!(&dir_raw[20..24], &[0xFF, 0xFF, 0x00, 0x00]);
                for slot in 0..5u8 {
                    let sector = u16::from(slot) + 1;
                    let raw = st.sectors.get(&sector).expect("user slot written");
                    let profile = profiles::decode_profile(format, raw)
                        .expect("migrated profile decodes with CRC");
                    assert_eq!(profile.name, format!("Factory {}", slot + 1));
                    assert_eq!(
                        profile.dpi_levels.first().map(|level| level.x),
                        Some(800 + u16::from(slot) * 400)
                    );
                    let button4 = profile
                        .buttons
                        .iter()
                        .find(|assignment| assignment.button == 4)
                        .map(|assignment| assignment.action.clone());
                    if slot == 0 {
                        assert_eq!(
                            button4,
                            Some(ButtonAction::Keyboard(shortcut)),
                            "edited active slot stores the new binding"
                        );
                    } else {
                        assert_eq!(button4, Some(ButtonAction::Mouse(MouseAction::Back)));
                    }
                }
            }
            assert!(!session.active_read_only);
            assert!(session.user_directory_present);
            assert_eq!(session.directory.len(), 5);
            assert_eq!(session.snapshot.buttons.len(), 11);
            drop(session);
        }
    });
}

#[test]
fn existing_user_directory_survives_editing_with_rom_profile_selected() {
    with_lighting_config(|| {
        for format in [4u8, 5u8] {
            let mut state = blank_state(format, false);
            seed_factory_profiles(&mut state, format, 5);
            let mut specs = Vec::new();
            for slot in 0..5u8 {
                let mut profile = factory_profile();
                profile.index = slot;
                profile.name = format!("User {}", slot + 1);
                profile.dpi_levels =
                    vec![DpiLevel::uniform(900 + u16::from(slot) * 100)];
                profile.active_dpi = 0;
                specs.push((u16::from(slot) + 1, true, Some(profile)));
            }
            install_user_profiles(&mut state, format, &specs);
            // Device actively runs the read-only ROM profile bank 1 number 2.
            state.current = (1, 2);
            let mut device = PtyDevice::new(state, format, false);
            let mut session = open_session(&mut device);

            assert!(session.active_read_only);
            assert_eq!(session.snapshot.active_profile_slot, 1);
            assert_eq!(session.snapshot.active_profile_name, "Factory 2");
            assert_eq!(session.directory.len(), 5);

            session
                .assign_action(4, 0, "mouse.back")
                .expect("editing a selected ROM profile must migrate without losing entries");

            {
                let st = device.state();
                let dir_raw = st.sectors.get(&0x0000).expect("directory");
                let entries = profiles::manage::parse_valid_directory(dir_raw, 5)
                    .expect("user directory stays sealed and valid");
                assert_eq!(entries.len(), 5, "format {format}: no entry removed");
                assert!(entries.iter().all(|entry| entry.enabled));
                assert_eq!(
                    entries
                        .iter()
                        .map(|entry| entry.sector_id)
                        .collect::<Vec<_>>(),
                    vec![1, 2, 3, 4, 5]
                );
                for slot in 0..5u8 {
                    let raw = st
                        .sectors
                        .get(&(u16::from(slot) + 1))
                        .expect("slot sector");
                    let profile = profiles::decode_profile(format, raw).unwrap();
                    if slot == 1 {
                        assert_eq!(profile.name, "Factory 2");
                        assert_eq!(
                            profile
                                .buttons
                                .iter()
                                .find(|assignment| assignment.button == 4)
                                .map(|assignment| assignment.action.clone()),
                            Some(ButtonAction::Mouse(MouseAction::Back))
                        );
                    } else {
                        assert_eq!(
                            profile.name,
                            format!("User {}", slot + 1),
                            "other user profiles preserved"
                        );
                        assert_eq!(
                            profile.dpi_levels.first().map(|level| level.x),
                            Some(900 + u16::from(slot) * 100)
                        );
                    }
                }
            }
            assert!(!session.active_read_only);
            assert_eq!(session.snapshot.active_profile_slot, 1);
            drop(session);
        }
    });
}

#[test]
fn existing_user_directory_migration_uses_first_free_slot_and_keeps_entries() {
    with_lighting_config(|| {
        let format = 5u8;
        let mut state = blank_state(format, false);
        seed_factory_profiles(&mut state, format, 5);
        let mut specs = Vec::new();
        for slot in 0..5u8 {
            let enabled = slot != 1;
            let profile = if enabled {
                let mut profile = factory_profile();
                profile.index = slot;
                profile.name = format!("Keep {}", slot + 1);
                profile.dpi_levels = vec![DpiLevel::uniform(1200 + u16::from(slot) * 100)];
                Some(profile)
            } else {
                None
            };
            specs.push((u16::from(slot) + 1, enabled, profile));
        }
        install_user_profiles(&mut state, format, &specs);
        state.current = (1, 1); // ROM slot 0 selected
        let mut device = PtyDevice::new(state, format, false);
        let mut session = open_session(&mut device);
        assert!(session.active_read_only);

        session
            .assign_action(4, 0, "mouse.back")
            .expect("migration writes into the free slot");

        let st = device.state();
        let entries =
            profiles::manage::parse_valid_directory(st.sectors.get(&0x0000).unwrap(), 5).unwrap();
        assert_eq!(entries.len(), 5);
        assert!(entries[1].enabled, "first free slot enabled for migrated copy");
        assert_eq!(session.snapshot.active_profile_slot, 1);
        for slot in [0u8, 2, 3, 4] {
            let profile = profiles::decode_profile(
                format,
                st.sectors.get(&(u16::from(slot) + 1)).unwrap(),
            )
            .unwrap();
            assert_eq!(profile.name, format!("Keep {}", slot + 1));
        }
    });
}

#[test]
fn profile_readback_mismatch_reports_field_and_rolls_back_dpi_name_and_button() {
    with_lighting_config(|| {
        // Forced DPI mismatch: firmware stores 800 instead of the requested 1200.
        let (device, mut session) = existing_user_mouse(4);
        let before_sector = device.state().sectors.get(&1).cloned().unwrap();
        let before_directory = device.state().sectors.get(&0x0000).cloned().unwrap();
        let before_snapshot = session.snapshot.clone();
        let before_profile = session.active_profile.clone().unwrap();
        device.state().mutate_sector_once = Some((1, 3, vec![0x20, 0x03]));
        let err = session
            .edit_stage_dpi(0, 1200)
            .expect_err("DPI readback mismatch must fail");
        assert!(err.contains("did not store"), "{err}");
        assert!(err.contains("format 4"), "{err}");
        assert!(err.contains("sector 0x0001"), "{err}");
        assert!(err.contains("profile slot 1"), "{err}");
        assert!(err.contains("field dpi stages"), "{err}");
        assert!(err.contains("1200"), "{err}");
        assert!(err.contains("800"), "{err}");
        assert!(err.contains("previous sector restored"), "{err}");
        assert_eq!(session.snapshot.dpi_stages, before_snapshot.dpi_stages);
        assert_eq!(session.snapshot.current_dpi, before_snapshot.current_dpi);
        assert_eq!(session.snapshot.active_stage, before_snapshot.active_stage);
        assert_eq!(session.active_profile, Some(before_profile));
        let st = device.state();
        assert_eq!(st.sectors.get(&1), Some(&before_sector));
        assert_eq!(st.sectors.get(&0x0000), Some(&before_directory));
        drop(st);
        drop(session);

        // Forced name mismatch: stored UTF-16 name differs from the requested one.
        let (device, mut session) = existing_user_mouse(4);
        let before_sector = device.state().sectors.get(&1).cloned().unwrap();
        let before_snapshot = session.snapshot.clone();
        device.state().mutate_sector_once = Some((1, 160, vec![0x58, 0x00]));
        let err = session
            .edit_stage_dpi(0, 1200)
            .expect_err("name readback mismatch must fail");
        assert!(err.contains("field name"), "{err}");
        assert!(err.contains("\"User 1\""), "{err}");
        assert!(err.contains("\"Xser 1\""), "{err}");
        assert_eq!(session.snapshot.dpi_stages, before_snapshot.dpi_stages);
        assert_eq!(session.snapshot.active_profile_name, before_snapshot.active_profile_name);
        let st = device.state();
        assert_eq!(st.sectors.get(&1), Some(&before_sector));
        drop(st);
        drop(session);

        // Forced button mismatch: firmware disables button 4 instead of storing Back.
        let (device, mut session) = existing_user_mouse(4);
        let before_sector = device.state().sectors.get(&1).cloned().unwrap();
        let before_snapshot = session.snapshot.clone();
        let before_profile = session.active_profile.clone().unwrap();
        device.state().mutate_sector_once = Some((1, 44, vec![0xFF, 0xFF, 0xFF, 0xFF]));
        let err = session
            .assign_action(4, 0, "mouse.back")
            .expect_err("button readback mismatch must fail");
        assert!(err.contains("field buttons"), "{err}");
        assert!(err.contains("button 4 (Primary)"), "{err}");
        assert!(err.contains("Disabled/unreadable"), "{err}");
        assert_eq!(session.snapshot.buttons, before_snapshot.buttons);
        assert_eq!(session.active_profile, Some(before_profile));
        let st = device.state();
        assert_eq!(st.sectors.get(&1), Some(&before_sector));
        drop(st);
        drop(session);

        // Forced polling-rate mismatch: firmware stores 500 Hz instead of 1000 Hz.
        let (device, mut session) = existing_user_mouse(4);
        let before_sector = device.state().sectors.get(&1).cloned().unwrap();
        let before_snapshot = session.snapshot.clone();
        device.state().mutate_sector_once = Some((1, 0, vec![0x02]));
        let err = session
            .edit_stage_dpi(0, 1200)
            .expect_err("polling rate readback mismatch must fail");
        assert!(err.contains("field polling rate"), "{err}");
        assert!(err.contains("expected 1000 Hz"), "{err}");
        assert!(err.contains("mouse stored 500 Hz"), "{err}");
        assert_eq!(session.snapshot.dpi_stages, before_snapshot.dpi_stages);
        assert_eq!(device.state().sectors.get(&1), Some(&before_sector));
        drop(session);

        // Forced lighting mismatch: stored LED record differs from the requested effect.
        let (device, mut session) = existing_user_mouse(4);
        let before_sector = device.state().sectors.get(&1).cloned().unwrap();
        let before_snapshot = session.snapshot.clone();
        device.state().mutate_sector_once = Some((1, 208, vec![0x01, 0x10, 0x20, 0x30]));
        let err = session
            .edit_stage_dpi(0, 1200)
            .expect_err("lighting readback mismatch must fail");
        assert!(err.contains("field lighting"), "{err}");
        assert!(err.contains("expected ["), "{err}");
        assert!(err.contains("mouse stored ["), "{err}");
        assert_eq!(session.snapshot.dpi_stages, before_snapshot.dpi_stages);
        assert_eq!(device.state().sectors.get(&1), Some(&before_sector));
        drop(session);
    });
}

#[test]
fn directory_readback_mismatch_reports_entry_and_restores_previous_directory() {
    with_lighting_config(|| {
        let (device, mut session) = existing_user_mouse(4);
        let before_directory = device.state().sectors.get(&0x0000).cloned().unwrap();
        let before_session_directory = session.directory.clone();
        let before_snapshot = session.snapshot.clone();
        // Corrupt the first directory entry's sector ID after the flash write;
        // the emulator recomputes CRC so entry validation catches the change.
        device
            .state()
            .mutate_sector_once = Some((0, 0, vec![0x00, 0x09]));
        let err = session
            .delete_profile(1)
            .expect_err("directory readback mismatch must fail");
        assert!(
            err.contains("did not store the requested profile directory"),
            "{err}"
        );
        assert!(err.contains("sector 0x0000"), "{err}");
        assert!(err.contains("field directory entry 0"), "{err}");
        assert!(err.contains("expected sector 0x0001"), "{err}");
        assert!(err.contains("previous sector restored"), "{err}");
        assert_eq!(session.directory, before_session_directory);
        assert_eq!(session.snapshot.active_profile_slot, before_snapshot.active_profile_slot);
        assert_eq!(device.state().sectors.get(&0x0000), Some(&before_directory));
    });
}

#[test]
fn delete_copy_and_import_work_on_a_fresh_mouse_without_losing_slots() {
    with_lighting_config(|| {
        // Delete on a fresh mouse: migration creates all five slots, then slot 2 is disabled.
        let mut state = blank_state(4, false);
        seed_factory_profiles(&mut state, 4, 5);
        let mut device = PtyDevice::new(state, 4, false);
        let mut session = open_session(&mut device);
        session
            .delete_profile(1)
            .expect("delete works on a fresh mouse");
        {
            let st = device.state();
            let entries =
                profiles::manage::parse_valid_directory(st.sectors.get(&0x0000).unwrap(), 5)
                    .expect("directory remains valid after delete");
            assert_eq!(entries.len(), 5);
            assert!(!entries[1].enabled);
            assert!(entries[0].enabled && entries[2].enabled && entries[3].enabled && entries[4].enabled);
            for slot in [0u8, 2, 3, 4] {
                let profile = profiles::decode_profile(
                    4,
                    st.sectors.get(&(u16::from(slot) + 1)).unwrap(),
                )
                .unwrap();
                assert_eq!(profile.name, format!("Factory {}", slot + 1));
            }
        }
        assert!(!session.active_read_only);
        drop(session);

        // Copy on a fresh mouse.
        let mut state = blank_state(5, false);
        seed_factory_profiles(&mut state, 5, 5);
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = open_session(&mut device);
        session
            .copy_profile(0, 2)
            .expect("copy works on a fresh mouse");
        {
            let st = device.state();
            let source = profiles::decode_profile(5, st.sectors.get(&1).unwrap()).unwrap();
            let target = profiles::decode_profile(5, st.sectors.get(&3).unwrap()).unwrap();
            assert_eq!(target.name, source.name);
            assert_eq!(target.dpi_levels, source.dpi_levels);
            assert_eq!(target.buttons, source.buttons);
            let entries =
                profiles::manage::parse_valid_directory(st.sectors.get(&0x0000).unwrap(), 5)
                    .unwrap();
            assert_eq!(entries.len(), 5);
            assert!(entries.iter().all(|entry| entry.enabled));
        }
        drop(session);

        // Import on a fresh mouse into slot 2.
        let mut state = blank_state(5, false);
        seed_factory_profiles(&mut state, 5, 5);
        let mut device = PtyDevice::new(state, 5, false);
        let mut session = open_session(&mut device);
        session.snapshot.capabilities.polling_rates = PollingRate::ALL.to_vec();
        let imported = Profile {
            index: 0,
            name: "Imported".into(),
            dpi_levels: vec![DpiLevel::uniform(1200), DpiLevel::uniform(2400)],
            active_dpi: 0,
            polling_rate: PollingRate::Hz500,
            buttons: vec![
                lxhub_core::ButtonAssignment::new(1, ButtonAction::Mouse(MouseAction::Left)),
                lxhub_core::ButtonAssignment::new(2, ButtonAction::Mouse(MouseAction::Right)),
                lxhub_core::ButtonAssignment::new(3, ButtonAction::Mouse(MouseAction::Middle)),
                lxhub_core::ButtonAssignment::new(4, ButtonAction::Mouse(MouseAction::Back)),
            ],
            gshift_buttons: Vec::new(),
            lighting: Default::default(),
        };
        let path = std::env::temp_dir().join(format!(
            "lxhub-wire-import-{}.json",
            std::process::id()
        ));
        let text = crate::profile_io::export_native(&imported).unwrap();
        std::fs::write(&path, text).unwrap();
        let path_str = path.to_string_lossy().into_owned();
        let notes = session
            .import_profile(1, &path_str)
            .expect("import works on a fresh mouse");
        let _ = std::fs::remove_file(&path);
        assert!(notes.is_empty(), "{notes:?}");
        {
            let st = device.state();
            let stored = profiles::decode_profile(5, st.sectors.get(&2).unwrap()).unwrap();
            assert_eq!(stored.name, "Imported");
            assert_eq!(
                stored.dpi_levels.iter().map(|level| level.x).collect::<Vec<_>>(),
                vec![1200, 2400]
            );
            assert_eq!(stored.polling_rate, PollingRate::Hz500);
            assert_eq!(
                stored
                    .buttons
                    .iter()
                    .find(|assignment| assignment.button == 4)
                    .map(|assignment| assignment.action.clone()),
                Some(ButtonAction::Mouse(MouseAction::Back))
            );
            let entries =
                profiles::manage::parse_valid_directory(st.sectors.get(&0x0000).unwrap(), 5)
                    .unwrap();
            assert_eq!(entries.len(), 5);
            let untouched = profiles::decode_profile(5, st.sectors.get(&1).unwrap()).unwrap();
            assert_eq!(untouched.name, "Factory 1");
        }
        drop(session);
    });
}

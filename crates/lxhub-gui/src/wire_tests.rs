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
use lxhub_hidpp::features::reprog_controls::CID_BACK;
use lxhub_hidpp::framing::Report;
use lxhub_hidpp::profiles;

use crate::session::Session;

const ONBOARD_INDEX: u8 = 2;
const REPROG_INDEX: u8 = 3;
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
                let mut buffer = [0u8; 20];
                loop {
                    if std::io::Read::read_exact(&mut master_reader, &mut buffer).is_err() {
                        break;
                    }
                    let request = match Report::decode(&buffer) {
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
    match request.feature_index {
        0 => match request.function_id() {
            // IRoot.getFeature
            0 => {
                let feature = u16::from_be_bytes([params[0], params[1]]);
                let index = match feature {
                    0x0001 => 1,
                    0x8100 => ONBOARD_INDEX,
                    0x1b04 if state.reprog_enabled => REPROG_INDEX,
                    _ => 0,
                };
                Ok(vec![index])
            }
            _ => Err(2),
        },
        1 => match request.function_id() {
            // IFeatureSet.getCount
            0 => {
                let count = if state.reprog_enabled { 3 } else { 2 };
                Ok(vec![count])
            }
            // IFeatureSet.getFeatureID (1-based)
            1 => match params[0] {
                1 => Ok(vec![0x00, 0x01]),
                2 => Ok(vec![0x81, 0x00]),
                3 if state.reprog_enabled => Ok(vec![0x1b, 0x04]),
                _ => Ok(vec![0xFF, 0xFF]),
            },
            _ => Err(2),
        },
        ONBOARD_INDEX => handle_onboard(state, staging, request, params),
        REPROG_INDEX if state.reprog_enabled => handle_reprog(state, request, params),
        _ => Err(2),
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
            Ok(vec![])
        }
        // getMode
        2 => Ok(vec![state.mode]),
        // setCurrentProfile
        3 => {
            state.current = (params[0], params[1]);
            state.current_history.push(state.current);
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
            if verify_crc16(&staging.data).is_err() {
                // Firmware rejects an unsealed sector; never commit it.
                return Err(2);
            }
            state.sectors.insert(staging.sector, staging.data);
            state.sector_writes.push(staging.sector);
            Ok(vec![])
        }
        // getCurrentDpiIndex
        11 => Ok(vec![0]),
        // setCurrentDpiIndex
        12 => Ok(vec![]),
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

fn open_session(device: &mut PtyDevice) -> Session {
    let session = Session::open(device.path.to_str().expect("utf8 pty path"), None)
        .expect("session opens over pty HID++ transport");
    device.close_extra_slave();
    session
}

#[test]
fn onboarding_a_fresh_f5_mouse_migrates_profile_and_applies_bindings() {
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

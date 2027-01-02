//! Integration tests for dynamic DPI levels and onboard profile management
//! over a mock transport that simulates sector-based onboard memory.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use lxhub_core::{DpiLevel, DpiRange, Profile};
use lxhub_hidpp::features::onboard::{
    OnboardProfiles, PROFILE_DIRECTORY_SECTOR, ProfileDirectoryEntry, parse_profile_directory,
};
use lxhub_hidpp::framing::Report;
use lxhub_hidpp::profiles::{decode_profile, encode_profile, levels, manage};
use lxhub_hidpp::{DEVICE_INDEX_DIRECT, HidppClient, HidppError, MockTransport};

const FEATURE_ID: u16 = 0x8100;
const FEATURE_INDEX: u8 = 5;
const FORMAT: u8 = 4;
const SECTOR_SIZE: u16 = 255;
const PROFILE_COUNT: u8 = 5;

/// In-memory onboard flash used by the mock transport.
#[derive(Default)]
struct Memory {
    sectors: BTreeMap<u16, Vec<u8>>,
    write_sector: Option<u16>,
    write_len: usize,
    write_buffer: Vec<u8>,
}

impl Memory {
    fn new(entries: &[ProfileDirectoryEntry], range: DpiRange) -> Self {
        let mut memory = Self::default();
        let directory = manage::encode_directory(entries, SECTOR_SIZE).unwrap();
        memory.sectors.insert(PROFILE_DIRECTORY_SECTOR, directory);
        for (slot, entry) in entries.iter().enumerate() {
            let profile = manage::default_profile(slot as u8, range);
            let payload = encode_profile(FORMAT, &profile, SECTOR_SIZE).unwrap();
            memory.sectors.insert(entry.sector_id, payload);
        }
        memory
    }

    fn put_profile(&mut self, sector: u16, profile: &Profile) {
        let payload = encode_profile(FORMAT, profile, SECTOR_SIZE).unwrap();
        self.sectors.insert(sector, payload);
    }

    fn raw_sector(&self, sector: u16) -> Vec<u8> {
        self.sectors.get(&sector).cloned().unwrap_or_default()
    }

    fn directory(&self) -> Vec<ProfileDirectoryEntry> {
        parse_profile_directory(&self.raw_sector(PROFILE_DIRECTORY_SECTOR))
    }
}

fn full_directory() -> Vec<ProfileDirectoryEntry> {
    (1..=PROFILE_COUNT)
        .map(|sector| ProfileDirectoryEntry {
            sector_id: u16::from(sector),
            enabled: true,
        })
        .collect()
}

fn memory_client(memory: Arc<Mutex<Memory>>) -> HidppClient<MockTransport> {
    let mut client = HidppClient::new(
        MockTransport::new(move |req: &Report| {
            let mut mem = memory.lock().unwrap();
            let params = req.params();
            match req.function_id() {
                5 => {
                    let sector = u16::from_be_bytes([params[0], params[1]]);
                    let offset = usize::from(u16::from_be_bytes([params[2], params[3]]));
                    let data = mem.sectors.get(&sector).cloned().ok_or_else(|| {
                        HidppError::InvalidData(format!("unmapped sector {sector}"))
                    })?;
                    let end = (offset + 16).min(data.len());
                    let mut block = vec![0xFFu8; 16];
                    block[..end - offset].copy_from_slice(&data[offset..end]);
                    req.reply(&block)
                }
                6 => {
                    let sector = u16::from_be_bytes([params[0], params[1]]);
                    let len = usize::from(u16::from_be_bytes([params[4], params[5]]));
                    mem.write_sector = Some(sector);
                    mem.write_len = len;
                    mem.write_buffer.clear();
                    req.reply(&[])
                }
                7 => {
                    mem.write_buffer.extend_from_slice(params);
                    req.reply(&[])
                }
                8 => {
                    let sector = mem.write_sector.take().unwrap_or(0);
                    let len = mem.write_len.min(mem.write_buffer.len());
                    let mut data = mem.write_buffer[..len].to_vec();
                    data.resize(usize::from(SECTOR_SIZE), 0xFF);
                    mem.sectors.insert(sector, data);
                    req.reply(&[])
                }
                _ => Err(HidppError::InvalidData("unexpected function".into())),
            }
        }),
        DEVICE_INDEX_DIRECT,
    );
    client.features_mut().insert(FEATURE_ID, FEATURE_INDEX);
    client
}

fn ladder_profile(stages: &[u16], active: u8) -> Profile {
    Profile {
        index: 0,
        name: "Ladder".into(),
        dpi_levels: stages
            .iter()
            .map(|value| DpiLevel::uniform(*value))
            .collect(),
        active_dpi: active,
        ..Profile::default()
    }
}

#[test]
fn removing_a_dpi_level_zeroes_the_trailing_slot_and_shifts_active() {
    let entries = full_directory();
    let memory = Arc::new(Mutex::new(Memory::new(&entries, DpiRange::default())));
    memory
        .lock()
        .unwrap()
        .put_profile(1, &ladder_profile(&[400, 800, 1600], 2));
    let mut client = memory_client(Arc::clone(&memory));

    let raw = OnboardProfiles::read_sector(&mut client, 1, SECTOR_SIZE).unwrap();
    let mut profile = decode_profile(FORMAT, &raw).unwrap();
    assert_eq!(profile.dpi_levels.len(), 3);

    // Removing an earlier stage shifts the active index down.
    levels::remove_level(&mut profile, 0).unwrap();
    assert_eq!(profile.active_dpi, 1);
    let payload = encode_profile(FORMAT, &profile, SECTOR_SIZE).unwrap();
    OnboardProfiles::write_sector(&mut client, 1, &payload).unwrap();

    let raw = OnboardProfiles::read_sector(&mut client, 1, SECTOR_SIZE).unwrap();
    let decoded = decode_profile(FORMAT, &raw).unwrap();
    assert_eq!(
        decoded.dpi_levels,
        vec![DpiLevel::uniform(800), DpiLevel::uniform(1600)]
    );
    assert_eq!(decoded.active_dpi, 1);
    // The third stage slot is zeroed so the device ignores it.
    assert_eq!(&raw[3 + 4..3 + 6], &[0, 0]);
}

#[test]
fn removing_the_active_dpi_level_clamps_to_remaining_stage() {
    let mut profile = ladder_profile(&[400, 800, 1600], 2);
    levels::remove_level(&mut profile, 2).unwrap();
    assert_eq!(profile.dpi_levels.len(), 2);
    assert_eq!(profile.active_dpi, 1);
    assert_eq!(profile.active_dpi_level(), Some(&DpiLevel::uniform(800)));
}

#[test]
fn cannot_remove_the_last_remaining_dpi_level() {
    let entries = full_directory();
    let memory = Arc::new(Mutex::new(Memory::new(&entries, DpiRange::default())));
    memory
        .lock()
        .unwrap()
        .put_profile(1, &ladder_profile(&[800], 0));
    let mut client = memory_client(Arc::clone(&memory));

    let raw = OnboardProfiles::read_sector(&mut client, 1, SECTOR_SIZE).unwrap();
    let mut profile = decode_profile(FORMAT, &raw).unwrap();
    let err = levels::remove_level(&mut profile, 0).unwrap_err();
    assert!(err.to_string().contains("last remaining DPI level"));
    assert_eq!(profile.dpi_levels.len(), 1);
}

#[test]
fn resetting_dpi_levels_repopulates_the_factory_ladder() {
    let entries = full_directory();
    let memory = Arc::new(Mutex::new(Memory::new(&entries, DpiRange::default())));
    memory
        .lock()
        .unwrap()
        .put_profile(1, &ladder_profile(&[800], 0));
    let mut client = memory_client(Arc::clone(&memory));

    let raw = OnboardProfiles::read_sector(&mut client, 1, SECTOR_SIZE).unwrap();
    let mut profile = decode_profile(FORMAT, &raw).unwrap();
    levels::reset_levels(&mut profile, DpiRange::default()).unwrap();
    let payload = encode_profile(FORMAT, &profile, SECTOR_SIZE).unwrap();
    OnboardProfiles::write_sector(&mut client, 1, &payload).unwrap();

    let raw = OnboardProfiles::read_sector(&mut client, 1, SECTOR_SIZE).unwrap();
    let decoded = decode_profile(FORMAT, &raw).unwrap();
    assert_eq!(
        decoded
            .dpi_levels
            .iter()
            .map(|level| level.x)
            .collect::<Vec<_>>(),
        vec![400, 800, 1600, 3200, 6400]
    );
    assert_eq!(decoded.active_dpi, 0);
}

#[test]
fn adding_a_dpi_level_round_trips_through_onboard_memory() {
    let entries = full_directory();
    let memory = Arc::new(Mutex::new(Memory::new(&entries, DpiRange::default())));
    memory
        .lock()
        .unwrap()
        .put_profile(1, &ladder_profile(&[800], 0));
    let mut client = memory_client(Arc::clone(&memory));

    let raw = OnboardProfiles::read_sector(&mut client, 1, SECTOR_SIZE).unwrap();
    let mut profile = decode_profile(FORMAT, &raw).unwrap();
    let range = DpiRange::default();
    let next = levels::next_level(range, &profile.dpi_levels);
    levels::add_level(&mut profile, next).unwrap();
    let payload = encode_profile(FORMAT, &profile, SECTOR_SIZE).unwrap();
    OnboardProfiles::write_sector(&mut client, 1, &payload).unwrap();

    let raw = OnboardProfiles::read_sector(&mut client, 1, SECTOR_SIZE).unwrap();
    let decoded = decode_profile(FORMAT, &raw).unwrap();
    assert_eq!(
        decoded.dpi_levels,
        vec![DpiLevel::uniform(800), DpiLevel::uniform(1600)]
    );
}

#[test]
fn deleting_the_last_active_profile_is_rejected() {
    let entries = vec![ProfileDirectoryEntry {
        sector_id: 1,
        enabled: true,
    }];
    let memory = Arc::new(Mutex::new(Memory::new(&entries, DpiRange::default())));
    let mut client = memory_client(Arc::clone(&memory));

    let err = manage::disable_slot(&mut client, &entries, 0, SECTOR_SIZE).unwrap_err();
    assert!(err.to_string().contains("last active profile"));
    let directory = memory.lock().unwrap().directory();
    assert!(
        directory
            .iter()
            .any(|entry| entry.sector_id == 1 && entry.enabled)
    );
}

#[test]
fn deleting_a_profile_disables_its_entry_and_keeps_slot_sectors() {
    let entries = full_directory();
    let memory = Arc::new(Mutex::new(Memory::new(&entries, DpiRange::default())));
    let mut client = memory_client(Arc::clone(&memory));

    let next = manage::disable_slot(&mut client, &entries, 1, SECTOR_SIZE).unwrap();
    assert_eq!(next.len(), 5);
    assert!(!next[1].enabled);
    assert_eq!(next[1].sector_id, 2);
    assert_eq!(manage::enabled_count(&next), 4);

    let stored = memory.lock().unwrap().directory();
    assert_eq!(stored, next);
    // Disabled entries stay in place so slot numbering is stable.
    assert_eq!(
        stored
            .iter()
            .map(|entry| entry.sector_id)
            .collect::<Vec<_>>(),
        vec![1, 2, 3, 4, 5]
    );
}

#[test]
fn creating_a_profile_reuses_a_disabled_slot_with_a_valid_payload() {
    let entries = full_directory();
    let memory = Arc::new(Mutex::new(Memory::new(&entries, DpiRange::default())));
    let mut client = memory_client(Arc::clone(&memory));

    let disabled = manage::disable_slot(&mut client, &entries, 1, SECTOR_SIZE).unwrap();
    let (next, slot) = manage::create_profile(
        &mut client,
        FORMAT,
        SECTOR_SIZE,
        PROFILE_COUNT,
        &disabled,
        DpiRange::default(),
        "Sniper",
    )
    .unwrap();
    assert_eq!(slot, 1);
    assert_eq!(next.len(), 5);
    assert!(next[1].enabled);
    assert_eq!(manage::enabled_count(&next), 5);

    let memory = memory.lock().unwrap();
    assert_eq!(memory.directory(), next);
    let raw = memory.raw_sector(next[1].sector_id);
    let profile = decode_profile(FORMAT, &raw).unwrap();
    assert_eq!(profile.name, "Sniper");
    assert_eq!(
        profile
            .dpi_levels
            .iter()
            .map(|level| level.x)
            .collect::<Vec<_>>(),
        vec![400, 800, 1600, 3200, 6400]
    );
}

#[test]
fn creating_a_profile_fails_when_every_slot_is_active() {
    let entries = full_directory();
    let memory = Arc::new(Mutex::new(Memory::new(&entries, DpiRange::default())));
    let mut client = memory_client(Arc::clone(&memory));

    let err = manage::create_profile(
        &mut client,
        FORMAT,
        SECTOR_SIZE,
        PROFILE_COUNT,
        &entries,
        DpiRange::default(),
        "Extra",
    )
    .unwrap_err();
    assert!(err.to_string().contains("already in use"));
    assert_eq!(
        manage::enabled_count(&memory.lock().unwrap().directory()),
        5
    );
}

#[test]
fn restoring_defaults_reenables_slots_and_repopulates_stage_ladders() {
    let entries = full_directory();
    let memory = Arc::new(Mutex::new(Memory::new(&entries, DpiRange::default())));
    let mut client = memory_client(Arc::clone(&memory));
    let after_first = manage::disable_slot(&mut client, &entries, 1, SECTOR_SIZE).unwrap();
    let after_second = manage::disable_slot(&mut client, &after_first, 3, SECTOR_SIZE).unwrap();
    assert_eq!(manage::enabled_count(&after_second), 3);
    memory
        .lock()
        .unwrap()
        .put_profile(1, &ladder_profile(&[100], 0));

    let restored = manage::restore_defaults(
        &mut client,
        FORMAT,
        SECTOR_SIZE,
        PROFILE_COUNT,
        &after_second,
        DpiRange::default(),
    )
    .unwrap();

    assert_eq!(restored, entries);
    assert_eq!(manage::enabled_count(&restored), 5);
    let memory = memory.lock().unwrap();
    assert_eq!(memory.directory(), entries);
    for entry in &restored {
        let raw = memory.raw_sector(entry.sector_id);
        let profile = decode_profile(FORMAT, &raw).unwrap();
        assert_eq!(
            profile
                .dpi_levels
                .iter()
                .map(|level| level.x)
                .collect::<Vec<_>>(),
            vec![400, 800, 1600, 3200, 6400]
        );
    }
}

#[test]
fn default_and_sniper_markers_round_trip_through_sector_indices() {
    let entries = full_directory();
    let mut memory = Memory::new(&entries, DpiRange::default());
    let source = Profile {
        index: 0,
        name: "Markers".into(),
        dpi_levels: vec![
            DpiLevel::uniform(400).with_default(),
            DpiLevel::uniform(800),
            DpiLevel::uniform(1600).with_sniper(),
        ],
        active_dpi: 2,
        ..Profile::default()
    };
    let raw = encode_profile(FORMAT, &source, SECTOR_SIZE).unwrap();
    assert_eq!(raw[1], 0);
    assert_eq!(raw[2], 2);
    let decoded = decode_profile(FORMAT, &raw).unwrap();
    assert!(decoded.dpi_levels[0].is_default);
    assert!(!decoded.dpi_levels[1].is_default);
    assert!(!decoded.dpi_levels[1].is_sniper);
    assert!(decoded.dpi_levels[2].is_sniper);
    assert_eq!(decoded.active_dpi, 0);
    memory.put_profile(1, &decoded);
}

#[test]
fn copying_a_profile_preserves_markers_and_remaps_the_index() {
    let entries = full_directory();
    let memory = Arc::new(Mutex::new(Memory::new(&entries, DpiRange::default())));
    let source = Profile {
        index: 0,
        name: "Aim".into(),
        dpi_levels: vec![
            DpiLevel::uniform(400).with_default(),
            DpiLevel::uniform(1600).with_sniper(),
            DpiLevel::uniform(3200),
        ],
        active_dpi: 0,
        ..Profile::default()
    };
    memory.lock().unwrap().put_profile(1, &source);
    let mut client = memory_client(Arc::clone(&memory));

    let copied = manage::copy_profile(&mut client, FORMAT, SECTOR_SIZE, &entries, 0, 3).unwrap();
    assert_eq!(copied.index, 3);
    assert_eq!(copied.name, "Aim");
    let memory = memory.lock().unwrap();
    assert_eq!(memory.directory(), entries);
    let target = decode_profile(FORMAT, &memory.raw_sector(4)).unwrap();
    assert_eq!(target.name, "Aim");
    assert!(target.dpi_levels[0].is_default);
    assert!(target.dpi_levels[1].is_sniper);
    assert_eq!(
        target
            .dpi_levels
            .iter()
            .map(|level| level.x)
            .collect::<Vec<_>>(),
        vec![400, 1600, 3200]
    );
    let untouched = decode_profile(FORMAT, &memory.raw_sector(2)).unwrap();
    assert_ne!(untouched.name, "Aim");
}

#[test]
fn initializing_a_disabled_slot_reenables_it_with_factory_defaults() {
    let entries = full_directory();
    let memory = Arc::new(Mutex::new(Memory::new(&entries, DpiRange::default())));
    let mut client = memory_client(Arc::clone(&memory));
    let disabled = manage::disable_slot(&mut client, &entries, 1, SECTOR_SIZE).unwrap();
    let (next, profile) = manage::initialize_slot(
        &mut client,
        FORMAT,
        SECTOR_SIZE,
        PROFILE_COUNT,
        &disabled,
        DpiRange::default(),
        1,
    )
    .unwrap();
    assert!(next[1].enabled);
    assert_eq!(profile.index, 1);
    let memory = memory.lock().unwrap();
    let decoded = decode_profile(FORMAT, &memory.raw_sector(2)).unwrap();
    assert_eq!(
        decoded
            .dpi_levels
            .iter()
            .map(|level| level.x)
            .collect::<Vec<_>>(),
        vec![400, 800, 1600, 3200, 6400]
    );
}

#[test]
fn directory_round_trips_the_known_layout() {
    let entries = vec![
        ProfileDirectoryEntry {
            sector_id: 0x0001,
            enabled: true,
        },
        ProfileDirectoryEntry {
            sector_id: 0x0005,
            enabled: false,
        },
    ];
    let raw = manage::encode_directory(&entries, SECTOR_SIZE).unwrap();
    assert_eq!(&raw[0..4], &[0x00, 0x01, 0x01, 0x00]);
    assert_eq!(&raw[4..8], &[0x00, 0x05, 0x00, 0x00]);
    assert_eq!(&raw[8..12], &[0xFF, 0xFF, 0x00, 0x00]);
    assert!(lxhub_hidpp::crc16::verify_crc16(&raw).is_ok());
    assert_eq!(parse_profile_directory(&raw), entries);
}

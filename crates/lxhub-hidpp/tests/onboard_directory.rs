//! Integration tests for the onboard profile directory (sector `0x0000`).

use lxhub_hidpp::features::onboard::{
    OnboardProfiles, PROFILE_DIRECTORY_SECTOR, ProfileDirectoryEntry, parse_profile_directory,
};
use lxhub_hidpp::framing::Report;
use lxhub_hidpp::{DEVICE_INDEX_DIRECT, HidppClient, HidppError, MockTransport};

fn onboard_client<F>(handler: F) -> HidppClient<MockTransport>
where
    F: FnMut(&Report) -> Result<Report, HidppError> + Send + 'static,
{
    let mut client = HidppClient::new(MockTransport::new(handler), DEVICE_INDEX_DIRECT);
    client.features_mut().insert(0x8100, 5);
    client
}

#[test]
fn parses_directory_entries_until_terminator() {
    let mut data = Vec::new();
    // sector 0x0001 enabled, sector 0x0005 disabled, then 0xFFFF terminator,
    // followed by stale bytes that must be ignored.
    data.extend_from_slice(&0x0001u16.to_be_bytes());
    data.extend_from_slice(&[0x01, 0x00]);
    data.extend_from_slice(&0x0005u16.to_be_bytes());
    data.extend_from_slice(&[0x00, 0x00]);
    data.extend_from_slice(&0xFFFFu16.to_be_bytes());
    data.extend_from_slice(&[0xFF, 0xFF]);
    data.extend_from_slice(&[0x00, 0x09, 0x01, 0x00]);

    let entries = parse_profile_directory(&data);
    assert_eq!(
        entries,
        vec![
            ProfileDirectoryEntry {
                sector_id: 0x0001,
                enabled: true
            },
            ProfileDirectoryEntry {
                sector_id: 0x0005,
                enabled: false
            },
        ]
    );
}

#[test]
fn erased_directory_is_empty() {
    let erased = [0xFFu8; 255];
    assert!(parse_profile_directory(&erased).is_empty());
    assert!(parse_profile_directory(&[]).is_empty());
}

#[test]
fn profile_sectors_reads_directory_and_skips_zero() {
    let mut directory = vec![0xFFu8; 255];
    // sector 0x0000 entry is ignored defensively, real profiles at 1 and 4.
    directory[0..4].copy_from_slice(&[0x00, 0x00, 0x01, 0x00]);
    directory[4..8].copy_from_slice(&[0x00, 0x01, 0x01, 0x00]);
    directory[8..12].copy_from_slice(&[0x00, 0x04, 0x01, 0x00]);
    directory[12..16].copy_from_slice(&[0xFF, 0xFF, 0xFF, 0xFF]);
    let expected = directory.clone();

    let mut client = onboard_client(move |req: &Report| {
        assert_eq!(req.function_id(), 5);
        let p = req.params();
        let sector = u16::from_be_bytes([p[0], p[1]]);
        assert_eq!(sector, PROFILE_DIRECTORY_SECTOR);
        let offset = usize::from(u16::from_be_bytes([p[2], p[3]]));
        let start = offset.min(expected.len() - 16);
        req.reply(&expected[start..start + 16])
    });

    let sectors = OnboardProfiles::profile_sectors(&mut client, 255).unwrap();
    assert_eq!(sectors, vec![0x0001, 0x0004]);
}

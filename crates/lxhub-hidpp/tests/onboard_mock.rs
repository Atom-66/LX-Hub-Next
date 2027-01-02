//! Integration tests for onboard memory transactions and onboard-profile
//! control functions over a mock transport.

use lxhub_hidpp::features::onboard::{CurrentProfile, OnboardOperatingMode, OnboardProfiles};
use lxhub_hidpp::framing::Report;
use lxhub_hidpp::{DEVICE_INDEX_DIRECT, HidppClient, HidppError, MockTransport, crc16};

const FEATURE_INDEX: u8 = 5;

fn onboard_client<F>(handler: F) -> HidppClient<MockTransport>
where
    F: FnMut(&Report) -> Result<Report, HidppError> + Send + 'static,
{
    let mut client = HidppClient::new(MockTransport::new(handler), DEVICE_INDEX_DIRECT);
    client.features_mut().insert(0x8100, FEATURE_INDEX);
    client
}

#[test]
fn sector_read_handles_partial_tail_block() {
    let sector_size: u16 = 255;
    let sector: Vec<u8> = (0..sector_size).map(|i| (i % 251) as u8).collect();
    let expected = sector.clone();

    let mut client = onboard_client(move |req: &Report| {
        assert_eq!(req.function_id(), 5);
        let p = req.params();
        let sector_index = u16::from_be_bytes([p[0], p[1]]);
        let offset = usize::from(u16::from_be_bytes([p[2], p[3]]));
        assert_eq!(sector_index, 7);
        req.reply(&sector[offset..offset + 16])
    });

    let data = OnboardProfiles::read_sector(&mut client, 7, sector_size).unwrap();
    assert_eq!(data, expected);
    // offsets 0,16,...,224 then 239 for the final overlapping block
    let requests = client.transport().written();
    assert_eq!(requests.len(), 16);
    assert_eq!(&requests[15].params()[2..4], &239u16.to_be_bytes());
}

#[test]
fn sector_write_uses_addr_write_then_chunks_then_end() {
    let data: Vec<u8> = (0..255u8).collect();
    let mut client = onboard_client(|req: &Report| req.reply(&[]));

    OnboardProfiles::write_sector(&mut client, 3, &data).unwrap();
    let requests = client.transport().written();
    assert_eq!(requests.len(), 1 + 16 + 1);

    let start = &requests[0];
    assert_eq!(start.function_id(), 6);
    assert_eq!(&start.params()[..6], &[0x00, 0x03, 0x00, 0x00, 0x00, 0xFF]);

    for (i, chunk) in data.chunks(16).enumerate() {
        let write = &requests[1 + i];
        assert_eq!(write.function_id(), 7);
        assert_eq!(&write.params()[..chunk.len()], chunk);
    }
    assert_eq!(requests.last().unwrap().function_id(), 8);
}

#[test]
fn onboard_desc_modes_profiles_and_dpi_index() {
    let mut client = onboard_client(|req: &Report| match req.function_id() {
        0 => req.reply(&[
            0x01, 0x03, 0x01, 0x05, 0x00, 0x0D, 0x10, 0x00, 0xFF, 0x02, 0x02,
        ]),
        1 => req.reply(&[]),
        2 => req.reply(&[1]),
        3 => req.reply(&[]),
        4 => req.reply(&[0x00, 0x02]),
        11 => req.reply(&[3]),
        12 => req.reply(&[]),
        _ => Err(HidppError::InvalidData("unexpected function".into())),
    });

    let desc = OnboardProfiles::get_desc(&mut client).unwrap();
    assert_eq!(desc.profile_count, 5);
    assert_eq!(desc.button_count, 0x0D);
    assert_eq!(desc.sector_size, 255);
    assert!(desc.has_g_shift());
    assert!(!desc.has_dpi_shift());
    assert!(desc.is_wireless());
    assert!(!desc.is_corded());

    assert_eq!(
        OnboardProfiles::get_mode(&mut client).unwrap(),
        OnboardOperatingMode::Onboard
    );
    OnboardProfiles::set_mode(&mut client, OnboardOperatingMode::Host).unwrap();
    assert_eq!(client.transport().last_written().unwrap().params()[0], 2);

    assert_eq!(
        OnboardProfiles::get_current_profile(&mut client).unwrap(),
        CurrentProfile { bank: 0, number: 2 }
    );
    OnboardProfiles::set_current_profile(&mut client, CurrentProfile { bank: 1, number: 4 })
        .unwrap();
    assert_eq!(
        &client.transport().last_written().unwrap().params()[..2],
        &[1, 4]
    );

    assert_eq!(
        OnboardProfiles::get_current_dpi_index(&mut client).unwrap(),
        3
    );
    OnboardProfiles::set_current_dpi_index(&mut client, 4).unwrap();
    assert_eq!(client.transport().last_written().unwrap().params()[0], 4);
    assert!(OnboardProfiles::set_current_dpi_index(&mut client, 5).is_err());
}

#[test]
fn crc_check_value_is_exported() {
    assert_eq!(crc16::crc16_ccitt_false(b"123456789"), 0x29B1);
}
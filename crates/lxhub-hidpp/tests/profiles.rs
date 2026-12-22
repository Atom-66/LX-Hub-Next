//! Round-trip tests for onboard profile formats 2, 3, and 4 at both known
//! sector sizes (255 and 256 bytes), including CRC-16 verification.

use lxhub_core::{
    ButtonAction, ButtonAssignment, DpiLevel, Key, KeyModifiers, KeyboardBinding, LightingConfig,
    LightingEffect, MediaKey, MouseAction, PollingRate, Profile, RgbColor,
};
use lxhub_hidpp::HidppError;
use lxhub_hidpp::crc16::{crc16_ccitt_false, verify_crc16};
use lxhub_hidpp::profiles::{decode_profile, encode_profile, format2, format3, format4, layout};

fn sample_profile() -> Profile {
    Profile {
        index: 0,
        name: "FPS".to_string(),
        dpi_levels: vec![
            DpiLevel::uniform(400),
            DpiLevel::uniform(800),
            DpiLevel::uniform(1600),
            DpiLevel::uniform(3200),
        ],
        active_dpi: 2,
        polling_rate: PollingRate::Hz500,
        buttons: vec![
            ButtonAssignment::new(4, ButtonAction::Mouse(MouseAction::Back)),
            ButtonAssignment::new(6, ButtonAction::GShift),
            ButtonAssignment::new(
                8,
                ButtonAction::Keyboard(KeyboardBinding::new(
                    KeyModifiers::new(true, true, false, false),
                    Key::C,
                )),
            ),
            ButtonAssignment::new(9, ButtonAction::Media(MediaKey::PlayPause)),
            ButtonAssignment::new(10, ButtonAction::Mouse(MouseAction::DpiUp)),
            ButtonAssignment::new(11, ButtonAction::Mouse(MouseAction::ScrollUp)),
        ],
        gshift_buttons: vec![
            ButtonAssignment::new(4, ButtonAction::Mouse(MouseAction::ProfileCycleUp)),
            ButtonAssignment::new(6, ButtonAction::Mouse(MouseAction::ProfileCycleDown)),
            ButtonAssignment::new(
                10,
                ButtonAction::Keyboard(KeyboardBinding::new(
                    KeyModifiers::new(true, false, false, false),
                    Key::Z,
                )),
            ),
            ButtonAssignment::new(11, ButtonAction::Media(MediaKey::VolumeUp)),
        ],
        lighting: LightingConfig {
            brightness: 100,
            effect: LightingEffect::Static(RgbColor::new(34, 211, 238)),
        },
    }
}

#[test]
fn round_trips_all_formats_and_sector_sizes() {
    let profile = sample_profile();
    for format in [2u8, 3, 4] {
        for sector_size in [255u16, 256] {
            let sector = encode_profile(format, &profile, sector_size).unwrap();
            assert_eq!(sector.len(), usize::from(sector_size));
            let decoded = decode_profile(format, &sector).unwrap();
            assert_eq!(
                decoded, profile,
                "format {format} sector_size {sector_size}"
            );
        }
    }
}

#[test]
fn format_modules_match_dispatch() {
    let profile = sample_profile();
    let sector = format2::encode(&profile, 255).unwrap();
    assert_eq!(sector, encode_profile(2, &profile, 255).unwrap());
    assert_eq!(format2::decode(&sector).unwrap(), profile);

    let sector = format3::encode(&profile, 255).unwrap();
    assert_eq!(format3::decode(&sector).unwrap(), profile);

    let sector = format4::encode(&profile, 255).unwrap();
    assert_eq!(format4::decode(&sector).unwrap(), profile);
    assert!(matches!(
        encode_profile(9, &profile, 255),
        Err(HidppError::InvalidData(_))
    ));
}

#[test]
fn sector_layout_matches_protocol_offsets() {
    let profile = sample_profile();
    let sector = format3::encode(&profile, 256).unwrap();

    // polling interval 2 ms for 500 Hz
    assert_eq!(sector[0], 2);
    // active DPI stage index
    assert_eq!(sector[1], 2);
    // DPI stages are 16-bit little-endian
    assert_eq!(&sector[3..5], &400u16.to_le_bytes());
    assert_eq!(&sector[9..11], &3200u16.to_le_bytes());
    // indicator color derived from the static lighting color
    assert_eq!(&sector[13..16], &[34, 211, 238]);
    // button 4 (Back) at 32 + 3*4
    assert_eq!(&sector[44..48], &[0x80, 0x01, 0x00, 0x08]);
    // button 6 (G-Shift) at 32 + 5*4
    assert_eq!(&sector[52..56], &[0x90, 0x0B, 0x00, 0x00]);
    // G-Shift layer starts at offset 96; button 4 (profile next) at 96 + 3*4
    assert_eq!(&sector[108..112], &[0x90, 0x08, 0x00, 0x00]);
    // G-Shift button 6 (profile prev) at 96 + 5*4
    assert_eq!(&sector[116..120], &[0x90, 0x09, 0x00, 0x00]);
    // G-Shift button 10 (Ctrl+Z) at 96 + 9*4
    assert_eq!(&sector[132..136], &[0x80, 0x02, 0x01, 0x1D]);
    // name as UTF-16LE at offset 160
    let name = "FPS"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect::<Vec<u8>>();
    assert_eq!(&sector[160..166], &name[..]);
    // LED record at 208: static mode + RGB
    assert_eq!(&sector[208..212], &[0x01, 34, 211, 238]);
    // trailing CRC is big-endian over the preceding bytes
    let expected_crc = crc16_ccitt_false(&sector[..254]);
    assert_eq!(&sector[254..256], &expected_crc.to_be_bytes());
    verify_crc16(&sector).unwrap();
}

#[test]
fn format4_clears_custom_animation_index() {
    let profile = sample_profile();
    let sector4 = format4::encode(&profile, 255).unwrap();
    assert_eq!(sector4[252], 0x00);
    let sector3 = format3::encode(&profile, 255).unwrap();
    assert_eq!(sector3[252], 0xFF);
}

#[test]
fn lighting_effects_round_trip() {
    let effects = [
        LightingEffect::Off,
        LightingEffect::Static(RgbColor::new(1, 2, 3)),
        LightingEffect::Breathing {
            color: RgbColor::new(4, 5, 6),
            period_ms: 4000,
        },
        LightingEffect::Cycle { period_ms: 5000 },
        LightingEffect::Wave { period_ms: 3000 },
    ];
    for effect in effects {
        let mut profile = sample_profile();
        profile.lighting = LightingConfig {
            brightness: 100,
            effect: effect.clone(),
        };
        let sector = format3::encode(&profile, 255).unwrap();
        let decoded = format3::decode(&sector).unwrap();
        assert_eq!(decoded.lighting.effect, effect);
    }
}

#[test]
fn corrupt_sector_fails_crc() {
    let sector = format2::encode(&sample_profile(), 255).unwrap();
    let mut corrupted = sector.clone();
    corrupted[200] ^= 0x01;
    match decode_profile(2, &corrupted) {
        Err(HidppError::Crc { expected, actual }) => assert_ne!(expected, actual),
        other => panic!("expected CRC error, got {other:?}"),
    }
}

#[test]
fn rejects_invalid_inputs() {
    let profile = sample_profile();
    assert!(matches!(
        format2::encode(&profile, 100),
        Err(HidppError::InvalidData(_))
    ));
    assert!(matches!(
        format2::decode(&[0u8; 10]),
        Err(HidppError::InvalidData(_))
    ));

    let mut too_many = sample_profile();
    too_many.dpi_levels = vec![DpiLevel::uniform(800); layout::MAX_DPI_STAGES + 1];
    assert!(matches!(
        format2::encode(&too_many, 255),
        Err(HidppError::InvalidData(_))
    ));

    let mut bad_rate = sample_profile();
    bad_rate.polling_rate = PollingRate::Hz2000;
    assert!(matches!(
        format2::encode(&bad_rate, 255),
        Err(HidppError::InvalidData(_))
    ));

    let mut bad_button = sample_profile();
    bad_button.buttons = vec![ButtonAssignment::new(17, ButtonAction::GShift)];
    assert!(matches!(
        format2::encode(&bad_button, 255),
        Err(HidppError::InvalidData(_))
    ));
}

#[test]
fn empty_name_and_minimal_profile_round_trip() {
    let profile = Profile {
        index: 0,
        name: String::new(),
        dpi_levels: vec![DpiLevel::uniform(800)],
        active_dpi: 0,
        polling_rate: PollingRate::Hz1000,
        buttons: Vec::new(),
        gshift_buttons: Vec::new(),
        lighting: LightingConfig::default(),
    };
    let sector = format2::encode(&profile, 255).unwrap();
    assert_eq!(format2::decode(&sector).unwrap(), profile);
}

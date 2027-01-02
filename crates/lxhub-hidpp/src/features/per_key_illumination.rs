//! HID++ 2.0 feature 0x8081 – PerKeyIllumination (PerKeyLighting v2).
//!
//! Zone updates are staged with one of the `set_*` functions and committed as
//! a frame with [`PerKeyIllumination::frame_end`]. The wire layout follows the
//! public HID++ 0x8081 contract (also documented by OpenLogi's
//! `per_key_lighting.rs`):
//!
//! - 0 `getInfo` with `[type=0, page, 0]` returns a long reply whose bytes
//!   `2..16` are the 14-byte (112-bit) presence bitfield for the page. Bit `i`
//!   (LSB-first inside each byte) marks zone `base + i` present. Pages cover
//!   zone IDs `0..=111`, `112..=223` and `224..=255`.
//! - 1 `setIndividualRgbZones` stages up to 4 `[id, r, g, b]` entries.
//! - 2 `setConsecutiveRgbZones` sets 5 consecutive zones starting at one ID.
//! - 3/4 delta-compressed consecutive setters (5-bit and 4-bit deltas).
//! - 5 `setRangeRgbZones` sets up to 3 `[first, last, r, g, b]` ranges.
//! - 6 `setRgbZonesSingleValue` sets the same colour on up to 13 zone IDs.
//! - 7 `frameEnd` takes `[persistence, frame_hi, frame_lo, next_hi, next_lo]`
//!   (frame counters are big-endian; pass `0` for one-shot updates).
//!
//! Replies echo the request parameters; a short reply or a changed echoed
//! zone/colour byte is treated as a failure (the firmware only partly applied
//! the request). `Busy` feature errors (code 8) are retried with the standard
//! 30/60/90 ms backoff.
//!
//! Zone IDs `0x00` and `0xFF` are end-of-list sentinels and are rejected.

use lxhub_core::RgbColor;

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::framing::{Report, ReportId};
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x8081;

/// Length of the zone-presence bitfield page returned by `getInfo`.
pub const ZONE_PRESENCE_PAGE_LEN: usize = 14;
/// Maximum zone IDs packed into one `setRgbZonesSingleValue` request.
pub const MAX_SINGLE_VALUE_ZONES: usize = 13;
/// Maximum individual `[id, r, g, b]` entries in `setIndividualRgbZones`.
pub const MAX_INDIVIDUAL_ZONES: usize = 4;
/// Maximum delta payload length for the compressed setters.
pub const DELTA_PACKED_LEN: usize = 15;

const FN_GET_INFO: u8 = 0x00;
const FN_SET_INDIVIDUAL_RGB_ZONES: u8 = 0x01;
const FN_SET_CONSECUTIVE_RGB_ZONES: u8 = 0x02;
const FN_SET_CONSECUTIVE_DELTA_5BIT: u8 = 0x03;
const FN_SET_CONSECUTIVE_DELTA_4BIT: u8 = 0x04;
const FN_SET_RANGE_RGB_ZONES: u8 = 0x05;
const FN_SET_RGB_ZONES_SINGLE_VALUE: u8 = 0x06;
const FN_FRAME_END: u8 = 0x07;

const TYPE_RGB_ZONE_PRESENCE: u8 = 0x00;
const ZONE_ID_SENTINEL_START: u8 = 0x00;
const ZONE_ID_SENTINEL_END: u8 = 0xFF;

/// HID++ 2.0 feature error code `Busy` (0x08).
const HIDPP_ERROR_BUSY: u8 = 0x08;
/// Solaar/OpenLogi retry delays when the device answers `Busy`.
const BUSY_BACKOFF_MS: [u64; 3] = [30, 60, 90];

/// Which 112-zone page a presence query covers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum ZonePresencePage {
    /// Zone IDs 0..=111.
    Zones0To111 = 0,
    /// Zone IDs 112..=223.
    Zones112To223 = 1,
    /// Zone IDs 224..=255.
    Zones224To255 = 2,
}

impl ZonePresencePage {
    pub const ALL: [ZonePresencePage; 3] = [
        ZonePresencePage::Zones0To111,
        ZonePresencePage::Zones112To223,
        ZonePresencePage::Zones224To255,
    ];

    pub const fn base(self) -> u16 {
        match self {
            ZonePresencePage::Zones0To111 => 0,
            ZonePresencePage::Zones112To223 => 112,
            ZonePresencePage::Zones224To255 => 224,
        }
    }
}

/// Storage persistence for [`PerKeyIllumination::frame_end`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum FramePersistence {
    /// Applied to RAM only.
    Volatile = 0,
    /// Applied to RAM and stored in EEPROM.
    VolatileAndNonVolatile = 1,
}

/// A contiguous range of zones filled with one colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbZoneRange {
    pub first_zone_id: u8,
    pub last_zone_id: u8,
    pub color: RgbColor,
}

/// Handler namespace for feature 0x8081.
pub struct PerKeyIllumination;

impl PerKeyIllumination {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// Reads one 14-byte presence bitfield page via `getInfo(type=0, page)`.
    pub fn get_rgb_zone_presence<T: Transport>(
        client: &mut HidppClient<T>,
        page: ZonePresencePage,
    ) -> Result<[u8; ZONE_PRESENCE_PAGE_LEN], HidppError> {
        let args = [TYPE_RGB_ZONE_PRESENCE, page as u8, 0];
        let reply = retry_busy(client, |client| {
            client.request_feature(FEATURE_ID, FN_GET_INFO, &args)
        })?;
        if reply.id != ReportId::Long {
            return Err(HidppError::InvalidData(
                "PerKeyIllumination.getInfo reply was short".into(),
            ));
        }
        let payload = reply.params();
        if payload.len() < 2 + ZONE_PRESENCE_PAGE_LEN {
            return Err(HidppError::InvalidData(format!(
                "PerKeyIllumination.getInfo reply has {} bytes, expected {}",
                payload.len(),
                2 + ZONE_PRESENCE_PAGE_LEN
            )));
        }
        if payload[0] != TYPE_RGB_ZONE_PRESENCE || payload[1] != page as u8 {
            return Err(HidppError::InvalidData(format!(
                "PerKeyIllumination.getInfo echoed [{}, {}], expected [{}, {}]",
                payload[0], payload[1], TYPE_RGB_ZONE_PRESENCE, page as u8
            )));
        }
        let mut bitfield = [0u8; ZONE_PRESENCE_PAGE_LEN];
        bitfield.copy_from_slice(&payload[2..2 + ZONE_PRESENCE_PAGE_LEN]);
        Ok(bitfield)
    }

    /// Queries all three presence pages and returns the present zone IDs
    /// sorted ascending, skipping sentinels `0` and `255`.
    pub fn present_zones<T: Transport>(client: &mut HidppClient<T>) -> Result<Vec<u8>, HidppError> {
        let mut zones = Vec::new();
        for page in ZonePresencePage::ALL {
            let bitfield = Self::get_rgb_zone_presence(client, page)?;
            collect_present_zones(page.base(), &bitfield, &mut zones);
        }
        zones.sort_unstable();
        zones.dedup();
        Ok(zones)
    }

    /// Stages up to four individual `[id, r, g, b]` zone colours (function 1).
    pub fn set_individual_rgb_zones<T: Transport>(
        client: &mut HidppClient<T>,
        zones: &[(u8, RgbColor)],
    ) -> Result<(), HidppError> {
        if zones.is_empty() {
            return Ok(());
        }
        let sent = zones.len().min(MAX_INDIVIDUAL_ZONES);
        let mut args = [0u8; 16];
        for (slot, &(zone_id, color)) in zones.iter().take(MAX_INDIVIDUAL_ZONES).enumerate() {
            validate_zone_id(zone_id)?;
            let base = slot * 4;
            args[base] = zone_id;
            args[base + 1] = color.r;
            args[base + 2] = color.g;
            args[base + 3] = color.b;
        }
        write_echoed(
            client,
            FN_SET_INDIVIDUAL_RGB_ZONES,
            &args,
            &[0, 4, 8, 12][..sent],
        )
    }

    /// Sets five consecutive zones starting at `first_zone_id` (function 2).
    pub fn set_consecutive_rgb_zones<T: Transport>(
        client: &mut HidppClient<T>,
        first_zone_id: u8,
        colors: [RgbColor; 5],
    ) -> Result<(), HidppError> {
        validate_zone_id(first_zone_id)?;
        let mut args = [0u8; 16];
        args[0] = first_zone_id;
        for (index, color) in colors.iter().enumerate() {
            let base = 1 + index * 3;
            args[base] = color.r;
            args[base + 1] = color.g;
            args[base + 2] = color.b;
        }
        write_echoed(client, FN_SET_CONSECUTIVE_RGB_ZONES, &args, &[0])
    }

    /// 5-bit signed delta setter for eight consecutive zones (function 3).
    pub fn set_consecutive_rgb_zones_delta_5bit<T: Transport>(
        client: &mut HidppClient<T>,
        first_zone_id: u8,
        packed: [u8; DELTA_PACKED_LEN],
    ) -> Result<(), HidppError> {
        validate_zone_id(first_zone_id)?;
        let mut args = [0u8; 16];
        args[0] = first_zone_id;
        args[1..=DELTA_PACKED_LEN].copy_from_slice(&packed);
        write_echoed(client, FN_SET_CONSECUTIVE_DELTA_5BIT, &args, &[0])
    }

    /// 4-bit signed delta setter for ten consecutive zones (function 4).
    pub fn set_consecutive_rgb_zones_delta_4bit<T: Transport>(
        client: &mut HidppClient<T>,
        first_zone_id: u8,
        packed: [u8; DELTA_PACKED_LEN],
    ) -> Result<(), HidppError> {
        validate_zone_id(first_zone_id)?;
        let mut args = [0u8; 16];
        args[0] = first_zone_id;
        args[1..=DELTA_PACKED_LEN].copy_from_slice(&packed);
        write_echoed(client, FN_SET_CONSECUTIVE_DELTA_4BIT, &args, &[0])
    }

    /// Sets up to three `[first, last, r, g, b]` ranges (function 5).
    pub fn set_range_rgb_zones<T: Transport>(
        client: &mut HidppClient<T>,
        ranges: &[RgbZoneRange],
    ) -> Result<(), HidppError> {
        if ranges.is_empty() {
            return Ok(());
        }
        let mut args = [0u8; 16];
        for (slot, range) in ranges.iter().take(3).enumerate() {
            validate_zone_id(range.first_zone_id)?;
            validate_zone_id(range.last_zone_id)?;
            let base = slot * 5;
            args[base] = range.first_zone_id;
            args[base + 1] = range.last_zone_id;
            args[base + 2] = range.color.r;
            args[base + 3] = range.color.g;
            args[base + 4] = range.color.b;
        }
        write_echoed(client, FN_SET_RANGE_RGB_ZONES, &args, &[0])
    }

    /// Sets one colour on up to thirteen zone IDs (function 6). Extra IDs are
    /// ignored by the firmware, so callers with more zones must chunk them
    /// (see [`PerKeyIllumination::set_zones_single_color`]).
    pub fn set_rgb_zones_single_value<T: Transport>(
        client: &mut HidppClient<T>,
        color: RgbColor,
        zone_ids: &[u8],
    ) -> Result<(), HidppError> {
        if zone_ids.is_empty() {
            return Ok(());
        }
        let mut args = [0u8; 16];
        args[0] = color.r;
        args[1] = color.g;
        args[2] = color.b;
        for (index, &zone_id) in zone_ids.iter().take(MAX_SINGLE_VALUE_ZONES).enumerate() {
            validate_zone_id(zone_id)?;
            args[3 + index] = zone_id;
        }
        write_echoed(client, FN_SET_RGB_ZONES_SINGLE_VALUE, &args, &[3])
    }

    /// Sets the same colour on every given zone, chunking to 13 IDs per
    /// request and committing one frame at the end.
    pub fn set_zones_single_color<T: Transport>(
        client: &mut HidppClient<T>,
        color: RgbColor,
        zone_ids: &[u8],
    ) -> Result<(), HidppError> {
        if zone_ids.is_empty() {
            return Ok(());
        }
        for chunk in zone_ids.chunks(MAX_SINGLE_VALUE_ZONES) {
            Self::set_rgb_zones_single_value(client, color, chunk)?;
        }
        Self::frame_end(client, FramePersistence::Volatile, 0, 0)
    }

    /// Commits the staged zones as a frame (function 7). Frame counters are
    /// big-endian; pass `0` for both for a one-shot update.
    pub fn frame_end<T: Transport>(
        client: &mut HidppClient<T>,
        persistence: FramePersistence,
        current_frame: u16,
        frames_till_next_change: u16,
    ) -> Result<(), HidppError> {
        let mut args = [0u8; 16];
        args[0] = persistence as u8;
        let [frame_hi, frame_lo] = current_frame.to_be_bytes();
        let [next_hi, next_lo] = frames_till_next_change.to_be_bytes();
        args[1..5].copy_from_slice(&[frame_hi, frame_lo, next_hi, next_lo]);
        retry_busy(client, |client| {
            client.request_feature(FEATURE_ID, FN_FRAME_END, &args)
        })?;
        Ok(())
    }

    /// Stages one individual zone colour and commits the frame in volatile
    /// memory.
    pub fn set_color<T: Transport>(
        client: &mut HidppClient<T>,
        zone_id: u8,
        r: u8,
        g: u8,
        b: u8,
    ) -> Result<(), HidppError> {
        validate_zone_id(zone_id)?;
        Self::set_individual_rgb_zones(client, &[(zone_id, RgbColor::new(r, g, b))])?;
        Self::frame_end(client, FramePersistence::Volatile, 0, 0)
    }
}

/// Decodes a 14-byte presence bitfield into zone IDs. `base` is the first
/// zone ID of the page; bits whose ID would exceed 255 and sentinel IDs are
/// skipped.
pub fn collect_present_zones(
    base: u16,
    bitfield: &[u8; ZONE_PRESENCE_PAGE_LEN],
    out: &mut Vec<u8>,
) {
    for (byte_index, byte) in bitfield.iter().enumerate() {
        for bit in 0..8u16 {
            if byte & (1 << bit) == 0 {
                continue;
            }
            let offset = (byte_index as u16) * 8 + bit;
            let Ok(zone_id) = u8::try_from(base + offset) else {
                continue;
            };
            if zone_id == ZONE_ID_SENTINEL_START || zone_id == ZONE_ID_SENTINEL_END {
                continue;
            }
            out.push(zone_id);
        }
    }
}

fn validate_zone_id(zone_id: u8) -> Result<(), HidppError> {
    if zone_id == ZONE_ID_SENTINEL_START || zone_id == ZONE_ID_SENTINEL_END {
        return Err(HidppError::InvalidData(format!(
            "per-key zone ID 0x{zone_id:02X} is an end-of-list sentinel"
        )));
    }
    Ok(())
}

fn is_busy(err: &HidppError) -> bool {
    match err {
        HidppError::Busy => true,
        HidppError::FeatureError { code, .. } => *code == HIDPP_ERROR_BUSY,
        HidppError::Protocol(code) => *code == HIDPP_ERROR_BUSY,
        _ => false,
    }
}

fn sleep_cancellable<T: Transport>(
    client: &HidppClient<T>,
    delay_ms: u64,
) -> Result<(), HidppError> {
    let mut remaining = delay_ms;
    while remaining > 0 {
        if client.transport().is_cancelled() {
            return Err(HidppError::Cancelled);
        }
        let chunk = remaining.min(10);
        std::thread::sleep(std::time::Duration::from_millis(chunk));
        remaining -= chunk;
    }
    if client.transport().is_cancelled() {
        return Err(HidppError::Cancelled);
    }
    Ok(())
}

fn retry_busy<T: Transport>(
    client: &mut HidppClient<T>,
    mut op: impl FnMut(&mut HidppClient<T>) -> Result<Report, HidppError>,
) -> Result<Report, HidppError> {
    for &delay_ms in &BUSY_BACKOFF_MS {
        match op(client) {
            Ok(reply) => return Ok(reply),
            Err(err) if is_busy(&err) => sleep_cancellable(client, delay_ms)?,
            Err(err) => return Err(err),
        }
    }
    op(client)
}

fn write_echoed<T: Transport>(
    client: &mut HidppClient<T>,
    function: u8,
    args: &[u8; 16],
    echoed: &[usize],
) -> Result<(), HidppError> {
    let reply = retry_busy(client, |client| {
        client.request_feature(FEATURE_ID, function, args)
    })?;
    if reply.id != ReportId::Long {
        return Err(HidppError::InvalidData(format!(
            "PerKeyIllumination function {function} reply was short"
        )));
    }
    let payload = reply.params();
    for &at in echoed {
        if payload[at] != args[at] {
            return Err(HidppError::InvalidData(format!(
                "PerKeyIllumination function {function} echo mismatch at byte {at}: got 0x{:02X}, expected 0x{:02X}",
                payload[at], args[at]
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::HidppClient;
    use crate::framing::{DEVICE_INDEX_DIRECT, Report};
    use crate::transport::MockTransport;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    const FEATURE_INDEX: u8 = 9;

    fn client<F>(handler: F) -> HidppClient<MockTransport>
    where
        F: FnMut(&Report) -> Result<Report, HidppError> + Send + 'static,
    {
        let mut client = HidppClient::new(MockTransport::new(handler), DEVICE_INDEX_DIRECT);
        client.features_mut().insert(FEATURE_ID, FEATURE_INDEX);
        client
    }

    #[test]
    fn stages_single_zone_and_commits_frame() {
        let mut client = client(|req| match req.function_id() {
            FN_SET_INDIVIDUAL_RGB_ZONES => {
                let mut reply = [0u8; 16];
                reply[..4].copy_from_slice(&req.params()[..4]);
                req.reply_long(&reply)
            }
            FN_FRAME_END => req.reply(&[]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        PerKeyIllumination::set_color(&mut client, 4, 0x11, 0x22, 0x33).unwrap();

        let written = client.transport().written();
        assert_eq!(written.len(), 2);
        assert_eq!(written[0].function_id(), FN_SET_INDIVIDUAL_RGB_ZONES);
        assert_eq!(
            &written[0].params()[..16],
            &[4, 0x11, 0x22, 0x33, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );
        assert_eq!(written[1].function_id(), FN_FRAME_END);
        assert_eq!(&written[1].params()[..16], &[0u8; 16]);
    }

    #[test]
    fn rejects_sentinel_zone_ids_before_writing() {
        for zone in [ZONE_ID_SENTINEL_START, ZONE_ID_SENTINEL_END] {
            let mut client = client(|req| req.reply(&[]));
            assert!(matches!(
                PerKeyIllumination::set_color(&mut client, zone, 1, 2, 3),
                Err(HidppError::InvalidData(_))
            ));
            assert!(client.transport().written().is_empty());
        }
    }

    #[test]
    fn presence_reads_three_pages_and_decode_bit_lsb_first() {
        // Zones: 1, 15, 99 (page 0), 112, 130 (page 1), 224, 240, 250..254
        // (page 2). Sentinel bits 0 and 255 and past-range bits are set too.
        let mut client = client(move |req| {
            assert_eq!(req.function_id(), FN_GET_INFO);
            let params = req.params();
            assert_eq!(params[0], TYPE_RGB_ZONE_PRESENCE);
            let mut reply = [0u8; 16];
            reply[0] = TYPE_RGB_ZONE_PRESENCE;
            reply[1] = params[1];
            let mut field = [0u8; 14];
            match params[1] {
                0 => {
                    field[0] = 1 << 0 | 1 << 1; // 0 (sentinel), 1
                    field[1] = 1 << 7; // 15
                    field[12] = 1 << 3; // 99
                }
                1 => {
                    field[0] = 1; // 112
                    field[2] = 1 << 2; // 130
                }
                2 => {
                    field[0] = 1; // 224
                    field[2] = 1 << 0; // 240
                    field[3] = 0x7C; // 250..254
                    field[13] = 0xFE; // ids past 255, skipped
                }
                _ => unreachable!(),
            }
            reply[2..16].copy_from_slice(&field);
            req.reply_long(&reply)
        });
        let zones = PerKeyIllumination::present_zones(&mut client).unwrap();
        assert_eq!(
            zones,
            vec![1, 15, 99, 112, 130, 224, 240, 250, 251, 252, 253, 254]
        );
    }

    #[test]
    fn single_value_chunks_more_than_thirteen_zones_and_commits_once() {
        let mut client = client(|req| {
            let params = req.params();
            match req.function_id() {
                FN_SET_RGB_ZONES_SINGLE_VALUE => {
                    let mut reply = [0u8; 16];
                    reply[..16].copy_from_slice(&params[..16]);
                    req.reply_long(&reply)
                }
                FN_FRAME_END => req.reply(&[]),
                _ => Err(HidppError::InvalidData("unexpected function".into())),
            }
        });
        let zones: Vec<u8> = (1..=27).collect();
        PerKeyIllumination::set_zones_single_color(&mut client, RgbColor::new(1, 2, 3), &zones)
            .unwrap();
        let written = client.transport().written();
        assert_eq!(written.len(), 4, "3 chunks + frame_end");
        assert_eq!(written[0].params()[3], 1);
        assert_eq!(written[0].params()[15], 13);
        assert_eq!(written[1].params()[3], 14);
        assert_eq!(written[1].params()[15], 26);
        assert_eq!(written[2].params()[3], 27);
        assert_eq!(written[3].function_id(), FN_FRAME_END);
        let frame = written[3].params();
        assert_eq!(&frame[..5], &[0, 0, 0, 0, 0]);
    }

    #[test]
    fn echo_mismatch_is_rejected() {
        let mut client = client(|req| match req.function_id() {
            FN_SET_RGB_ZONES_SINGLE_VALUE => {
                let mut reply = [0u8; 16];
                reply[..16].copy_from_slice(&req.params()[..16]);
                reply[3] = 99; // device claims a different zone
                req.reply_long(&reply)
            }
            _ => req.reply(&[]),
        });
        let err = PerKeyIllumination::set_rgb_zones_single_value(
            &mut client,
            RgbColor::new(1, 2, 3),
            &[5],
        )
        .unwrap_err();
        assert!(err.to_string().contains("echo mismatch"), "{err}");
    }

    #[test]
    fn short_reply_is_rejected() {
        let mut client = client(|req| req.reply_short(&[1, 2, 3]));
        assert!(
            PerKeyIllumination::set_rgb_zones_single_value(
                &mut client,
                RgbColor::new(1, 2, 3),
                &[5]
            )
            .is_err()
        );
    }

    #[test]
    fn busy_feature_errors_retry_with_backoff_and_succeed() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let counter = attempts.clone();
        let mut client = client(move |req| {
            if counter.fetch_add(1, Ordering::SeqCst) < 2 {
                return Ok(req.error_reply(HIDPP_ERROR_BUSY));
            }
            let mut reply = [0u8; 16];
            reply[0] = 1;
            reply[1] = 2;
            reply[2] = 3;
            reply[3] = req.params()[3];
            req.reply_long(&reply)
        });
        let started = std::time::Instant::now();
        PerKeyIllumination::set_rgb_zones_single_value(&mut client, RgbColor::new(1, 2, 3), &[7])
            .unwrap();
        let elapsed = started.elapsed();
        assert_eq!(attempts.load(Ordering::SeqCst), 3);
        assert!(
            elapsed >= std::time::Duration::from_millis(80),
            "{elapsed:?}"
        );
        assert!(
            elapsed < std::time::Duration::from_millis(500),
            "{elapsed:?}"
        );
    }

    #[test]
    fn frame_end_encodes_persistence_and_big_endian_counters() {
        let mut client = client(|req| match req.function_id() {
            FN_FRAME_END => req.reply(&[]),
            _ => Err(HidppError::InvalidData("unexpected".into())),
        });
        PerKeyIllumination::frame_end(
            &mut client,
            FramePersistence::VolatileAndNonVolatile,
            0x1234,
            0xABCD,
        )
        .unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(&request.params()[..5], &[1, 0x12, 0x34, 0xAB, 0xCD]);
    }

    #[test]
    fn staging_failure_does_not_commit() {
        let mut client = client(|req| match req.function_id() {
            FN_SET_INDIVIDUAL_RGB_ZONES => Err(HidppError::FeatureError {
                feature_index: FEATURE_INDEX,
                function_id: FN_SET_INDIVIDUAL_RGB_ZONES,
                code: 2,
            }),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        assert!(PerKeyIllumination::set_color(&mut client, 7, 1, 2, 3).is_err());
        let written = client.transport().written();
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].function_id(), FN_SET_INDIVIDUAL_RGB_ZONES);
    }
}

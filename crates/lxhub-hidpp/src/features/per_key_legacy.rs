//! HID++ 2.0 feature 0x8080 – legacy `PerKeyLighting`.
//!
//! Older G-series keyboards expose 0x8080 instead of 0x8081. The feature takes
//! a stream of raw 64-byte report-`0x12` frames, each carrying up to 14
//! `(keyID, r, g, b)` entries, followed by a regular HID++ long request
//! function 5 that commits the staged frame. Key IDs are HID keyboard usage
//! codes (`0x00..=0xe8` covers the whole board including modifiers).
//!
//! A frame that the firmware rejects produces an asynchronous HID++ feature
//! error addressed to the raw frame header. After writing the last raw frame
//! we fence the stream with an IRoot ping (function 1): the device answers in
//! order, so once the ping replies every error from an earlier frame has been
//! seen and the commit is only sent when none arrived (matching OpenLogi's
//! `set_color_per_key`).

use lxhub_core::RgbColor;

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::framing::ReportId;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x8080;

/// Raw "set group keys" report ID (64-byte very-long HID++ report).
pub const REPORT_SET_KEYS: u8 = 0x12;
/// Function byte layout `function_id << 4 | software_id`.
const SW_ID: u8 = 0x0a;
const FN_SET_KEY_RANGE: u8 = 0x3;
/// Commit request function on the feature.
pub const FN_FRAME_END: u8 = 0x5;
const SET_RANGE_MODE: u8 = 0x01;
/// Maximum `(keyID, r, g, b)` entries in one raw 64-byte frame.
pub const KEYS_PER_FRAME: usize = 14;
/// Highest HID keyboard usage streamed for a whole-board colour.
pub const LAST_KEY_ID: u8 = 0xE8;
const REPORT_LEN: usize = 64;
const RAW_FUNCTION_BYTE: u8 = (FN_SET_KEY_RANGE << 4) | SW_ID;

/// Handler namespace for legacy feature 0x8080.
pub struct PerKeyLegacy;

impl PerKeyLegacy {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// Paints every key (`0x00..=0xe8`) with one colour and commits the frame.
    pub fn set_all_keys_color<T: Transport>(
        client: &mut HidppClient<T>,
        color: RgbColor,
    ) -> Result<(), HidppError> {
        let keys: Vec<u8> = (0..=LAST_KEY_ID).collect();
        let entries: Vec<(u8, RgbColor)> = keys.into_iter().map(|key| (key, color)).collect();
        Self::set_keys_color(client, &entries)
    }

    /// Paints an explicit `(key usage, colour)` list in 14-entry raw frames
    /// and commits. An async feature error for any frame aborts before commit.
    pub fn set_keys_color<T: Transport>(
        client: &mut HidppClient<T>,
        entries: &[(u8, RgbColor)],
    ) -> Result<(), HidppError> {
        if entries.is_empty() {
            return Err(HidppError::InvalidData(
                "legacy per-key write has no key entries".into(),
            ));
        }
        let feature_index = client.feature_index(FEATURE_ID)?;
        let device_index = client.device_index();
        let frames = per_key_frames(device_index, feature_index, entries);

        for frame in &frames {
            client.write_raw(frame)?;
        }

        // Fence the raw stream with an IRoot ping and collect any feature error
        // addressed to the frame header while waiting for its reply.
        let mut frame_error: Option<u8> = None;
        client.request_with_id_observer(
            ReportId::Long,
            0,
            1,
            &[0x00, 0x00, 0x00],
            &mut |report| {
                if frame_error.is_some() {
                    return;
                }
                if let Some(info) = report.error_info()
                    && info.feature_index == feature_index
                    && info.function_byte == RAW_FUNCTION_BYTE
                {
                    frame_error = Some(info.code);
                }
            },
        )?;
        if let Some(code) = frame_error {
            return Err(HidppError::FeatureError {
                feature_index,
                function_id: FN_SET_KEY_RANGE,
                code,
            });
        }

        client.request_with_id(ReportId::Long, feature_index, FN_FRAME_END, &[0u8; 16])?;
        Ok(())
    }
}

/// Builds the raw 64-byte report-`0x12` frames for a list of key entries.
pub fn per_key_frames(
    device_index: u8,
    feature_index: u8,
    entries: &[(u8, RgbColor)],
) -> Vec<[u8; REPORT_LEN]> {
    let mut reports = Vec::new();
    for chunk in entries.chunks(KEYS_PER_FRAME) {
        let mut report = [0u8; REPORT_LEN];
        report[0] = REPORT_SET_KEYS;
        report[1] = device_index;
        report[2] = feature_index;
        report[3] = RAW_FUNCTION_BYTE;
        report[5] = SET_RANGE_MODE;
        // Only the last frame is short; declaring 14 there would hand the
        // firmware zeroed entries as real keys.
        report[7] = chunk.len() as u8;
        for (index, &(key, color)) in chunk.iter().enumerate() {
            let base = 8 + index * 4;
            report[base] = key;
            report[base + 1] = color.r;
            report[base + 2] = color.g;
            report[base + 3] = color.b;
        }
        reports.push(report);
    }
    reports
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::HidppClient;
    use crate::framing::{DEVICE_INDEX_DIRECT, Report};
    use crate::transport::MockTransport;

    const FEATURE_INDEX: u8 = 12;

    fn client<F>(handler: F) -> HidppClient<MockTransport>
    where
        F: FnMut(&Report) -> Result<Report, HidppError> + Send + 'static,
    {
        let mut client = HidppClient::new(MockTransport::new(handler), DEVICE_INDEX_DIRECT);
        client.features_mut().insert(FEATURE_ID, FEATURE_INDEX);
        client
    }

    #[test]
    fn frames_cover_all_keys_with_fourteen_entries_per_frame() {
        let color = RgbColor::new(1, 2, 3);
        let frames = per_key_frames(0xFF, 7, &[(10, color), (11, color)]);
        assert_eq!(frames.len(), 1);
        assert_eq!(frames[0][0], REPORT_SET_KEYS);
        assert_eq!(frames[0][1], 0xFF);
        assert_eq!(frames[0][2], 7);
        assert_eq!(frames[0][3], RAW_FUNCTION_BYTE);
        assert_eq!(frames[0][5], SET_RANGE_MODE);
        assert_eq!(frames[0][7], 2);
        assert_eq!(&frames[0][8..12], &[10, 1, 2, 3]);
        assert_eq!(&frames[0][12..16], &[11, 1, 2, 3]);

        let all_keys: Vec<u8> = (0..=LAST_KEY_ID).collect();
        let total = all_keys.len();
        let frames = per_key_frames(
            0xFF,
            7,
            &all_keys.iter().map(|&k| (k, color)).collect::<Vec<_>>(),
        );
        assert_eq!(frames.len(), total.div_ceil(14));
        assert_eq!(frames.len(), 17);
        assert_eq!(frames[16][7], (total % 14) as u8);
    }

    #[test]
    fn all_keys_color_streams_frames_pings_and_commits() {
        let mut client = client(|req| match req.function_id() {
            1 => req.reply(&[0, 0, 0]),
            FN_FRAME_END => req.reply(&[]),
            _ => Err(HidppError::InvalidData("unexpected".into())),
        });
        PerKeyLegacy::set_all_keys_color(&mut client, RgbColor::new(9, 8, 7)).unwrap();
        assert_eq!(client.transport().raw_written().len(), 17);
        let written = client.transport().written();
        // ping (root fn1) + commit
        assert_eq!(written.len(), 2);
        assert_eq!(written[0].feature_index, 0);
        assert_eq!(written[0].function_id(), 1);
        assert_eq!(written[1].feature_index, FEATURE_INDEX);
        assert_eq!(written[1].function_id(), FN_FRAME_END);
        assert_eq!(&written[1].params()[..16], &[0u8; 16]);
    }

    #[test]
    fn rejected_frame_error_prevents_commit() {
        let error_report = Report {
            id: ReportId::Short,
            device_index: DEVICE_INDEX_DIRECT,
            feature_index: 0xFF,
            function_byte: FEATURE_INDEX,
            params: {
                let mut params = [0u8; 16];
                params[0] = RAW_FUNCTION_BYTE;
                params[1] = 2;
                params
            },
        };
        let transport = MockTransport::new(|req: &Report| match req.function_id() {
            1 => req.reply(&[0, 0, 0]),
            FN_FRAME_END => req.reply(&[]),
            _ => Err(HidppError::InvalidData("unexpected".into())),
        })
        .with_raw_handler(move |_bytes| Ok(Some(error_report.clone())));
        let mut client = HidppClient::new(transport, DEVICE_INDEX_DIRECT);
        client.features_mut().insert(FEATURE_ID, FEATURE_INDEX);
        let err =
            PerKeyLegacy::set_keys_color(&mut client, &[(4, RgbColor::new(1, 2, 3))]).unwrap_err();
        assert!(matches!(
            err,
            HidppError::FeatureError {
                feature_index: FEATURE_INDEX,
                function_id: 3,
                code: 2
            }
        ));
        let written = client.transport().written();
        assert!(
            written
                .iter()
                .all(|report| report.function_id() != FN_FRAME_END),
            "commit must not be sent after a rejected frame"
        );
    }

    #[test]
    fn empty_entries_are_rejected_before_any_write() {
        let mut client = client(|req| req.reply(&[]));
        assert!(PerKeyLegacy::set_keys_color(&mut client, &[]).is_err());
        assert!(client.transport().raw_written().is_empty());
        assert!(client.transport().written().is_empty());
    }
}

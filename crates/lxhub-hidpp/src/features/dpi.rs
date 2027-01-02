//! HID++ 2.0 feature 0x2201 – AdjustableDpi.
//!
//! Functions: 0 `getSensorCount()`, 1 `getSensorDpiList(sensor)`,
//! 2 `getSensorDpi(sensor)`, 3 `setSensorDpi(sensor, dpi)`.
//!
//! DPI values on the wire are 16-bit big-endian. A DPI list reply starts with
//! the sensor index echoed in byte 0 followed by big-endian `u16` entries:
//! `0x0000` terminates the list; a value with the top three bits set (`0xE000`
//! marker, low 13 bits = step) is followed by a `u16` end value and expands the
//! arithmetic range from the previous entry up to that end value. The end
//! value is kept even when it is not on the step grid (for example step 400
//! ending at 1500 yields 500, 900, 1300 and 1500).
//!
//! `getSensorDpi` carries the default DPI only from feature version 1 onwards;
//! version 0 replies hold just the sensor echo and current DPI. A zero default
//! also means the sensor does not report one, so [`SensorDpi::default`] is
//! optional.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::{be_u16, require_params};
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x2201;

const FN_GET_SENSOR_COUNT: u8 = 0;
const FN_GET_SENSOR_DPI_LIST: u8 = 1;
const FN_GET_SENSOR_DPI: u8 = 2;
const FN_SET_SENSOR_DPI: u8 = 3;

/// Range marker in a DPI list entry: top three bits set.
const RANGE_MARKER_MASK: u16 = 0xE000;
const RANGE_STEP_MASK: u16 = 0x1FFF;
/// Defensive cap when expanding range entries.
const MAX_DPI_ENTRIES: usize = 4096;

/// Current and (when reported) default DPI of a sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensorDpi {
    pub sensor: u8,
    pub current: u16,
    /// Default DPI reported by feature version 1+; `None` for version 0 or a
    /// zero/omitted default field.
    pub default: Option<u16>,
}

/// Handler namespace for feature 0x2201.
pub struct AdjustableDpi;

impl AdjustableDpi {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getSensorCount()` – number of adjustable sensors.
    pub fn sensor_count<T: Transport>(client: &mut HidppClient<T>) -> Result<u8, HidppError> {
        let reply = client.request_feature_short(FEATURE_ID, FN_GET_SENSOR_COUNT, &[0, 0, 0])?;
        reply.params().first().copied().ok_or_else(|| {
            HidppError::InvalidData("AdjustableDpi.getSensorCount reply is empty".into())
        })
    }

    /// `getSensorDpiList(sensor)` – expanded, sorted and deduplicated list of
    /// supported DPI values.
    pub fn sensor_dpi_list<T: Transport>(
        client: &mut HidppClient<T>,
        sensor: u8,
    ) -> Result<Vec<u16>, HidppError> {
        let reply =
            client.request_feature_short(FEATURE_ID, FN_GET_SENSOR_DPI_LIST, &[sensor, 0, 0])?;
        let params = reply.params();
        // Byte 0 echoes the sensor index; entries start at byte 1.
        if params.first().copied() != Some(sensor) {
            return Err(HidppError::InvalidData(format!(
                "AdjustableDpi.getSensorDpiList reply echoed sensor {} instead of {sensor}",
                params.first().copied().unwrap_or(0xFF)
            )));
        }
        let entries = params.get(1..).unwrap_or(&[]);
        let mut values = Vec::new();
        let mut cursor = 0usize;
        while cursor + 1 < entries.len() {
            let value = u16::from_be_bytes([entries[cursor], entries[cursor + 1]]);
            if value == 0 {
                break;
            }
            if value & RANGE_MARKER_MASK == RANGE_MARKER_MASK {
                let step = value & RANGE_STEP_MASK;
                let end = entries
                    .get(cursor + 2..cursor + 4)
                    .map(|b| u16::from_be_bytes([b[0], b[1]]))
                    .ok_or_else(|| {
                        HidppError::InvalidData(
                            "AdjustableDpi.getSensorDpiList range entry has no end value".into(),
                        )
                    })?;
                if end & RANGE_MARKER_MASK == RANGE_MARKER_MASK {
                    return Err(HidppError::InvalidData(format!(
                        "AdjustableDpi.getSensorDpiList range end 0x{end:04x} is another range marker"
                    )));
                }
                let previous = *values.last().ok_or_else(|| {
                    HidppError::InvalidData(
                        "AdjustableDpi.getSensorDpiList range entry has no preceding value".into(),
                    )
                })?;
                if step == 0 || end < previous {
                    return Err(HidppError::InvalidData(format!(
                        "AdjustableDpi.getSensorDpiList invalid range (step {step}, end {end}, previous {previous})"
                    )));
                }
                let mut next = u32::from(previous) + u32::from(step);
                while next <= u32::from(end) {
                    if values.len() >= MAX_DPI_ENTRIES {
                        return Err(HidppError::InvalidData(
                            "AdjustableDpi.getSensorDpiList range expansion exceeded the supported value limit"
                                .into(),
                        ));
                    }
                    values.push(next as u16);
                    next += u32::from(step);
                }
                // Keep an off-grid endpoint (for example 1500 for step 400).
                if values.last() != Some(&end) {
                    if values.len() >= MAX_DPI_ENTRIES {
                        return Err(HidppError::InvalidData(
                            "AdjustableDpi.getSensorDpiList range expansion exceeded the supported value limit"
                                .into(),
                        ));
                    }
                    values.push(end);
                }
                cursor += 4;
            } else {
                values.push(value);
                cursor += 2;
            }
        }
        values.sort_unstable();
        values.dedup();
        Ok(values)
    }

    /// `getSensorDpi(sensor)`.
    ///
    /// Byte 0 echoes the sensor, bytes 1..3 hold the current DPI. Feature
    /// version 1 and later add the default DPI in bytes 3..5; version 0
    /// replies end after the current DPI. A missing or zero default is
    /// reported as `None`.
    pub fn sensor_dpi<T: Transport>(
        client: &mut HidppClient<T>,
        sensor: u8,
    ) -> Result<SensorDpi, HidppError> {
        let version = client.features().version(FEATURE_ID);
        let reply = client.request_feature_short(FEATURE_ID, FN_GET_SENSOR_DPI, &[sensor, 0, 0])?;
        let params = reply.params();
        crate::diag::debug_line(
            "0x2201",
            &format!(
                "getSensorDpi(sensor={sensor}, version={version}) reply report={} raw={}",
                match reply.id {
                    crate::framing::ReportId::Short => "short",
                    crate::framing::ReportId::Long => "long",
                },
                crate::diag::hex(params)
            ),
        );
        require_params(params, 3, "AdjustableDpi.getSensorDpi")?;
        if params[0] != sensor {
            return Err(HidppError::InvalidData(format!(
                "AdjustableDpi.getSensorDpi reply echoed sensor {} instead of {sensor}",
                params[0]
            )));
        }
        let current = be_u16(params, 1)?;
        let default = if version >= 1 && params.len() >= 5 {
            match be_u16(params, 3)? {
                0 => None,
                value => Some(value),
            }
        } else {
            None
        };
        Ok(SensorDpi {
            sensor: params[0],
            current,
            default,
        })
    }

    /// `setSensorDpi(sensor, dpi)`.
    ///
    /// Sends a long (`0x11`) report. Hardware testing on the wired G502 X
    /// (`0x2201` v2) shows the short form is rejected with HID++ error `0x02`
    /// (invalid argument) while the same three parameter bytes padded into a
    /// long report are accepted; the fourth byte (DPI indicator level in
    /// version 2) is left as zero. All multi-byte values are big-endian.
    pub fn set_sensor_dpi<T: Transport>(
        client: &mut HidppClient<T>,
        sensor: u8,
        dpi: u16,
    ) -> Result<(), HidppError> {
        let bytes = dpi.to_be_bytes();
        let params = [sensor, bytes[0], bytes[1]];
        crate::diag::debug_line(
            "0x2201",
            &format!(
                "setSensorDpi request sensor={sensor} dpi={dpi} raw_payload={}",
                crate::diag::hex(&params)
            ),
        );
        let reply = client.request_feature_long(FEATURE_ID, FN_SET_SENSOR_DPI, &params)?;
        crate::diag::debug_line(
            "0x2201",
            &format!(
                "setSensorDpi reply raw={}",
                crate::diag::hex(reply.params())
            ),
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::HidppClient;
    use crate::framing::{DEVICE_INDEX_DIRECT, Report, ReportId};
    use crate::transport::MockTransport;

    fn client<F>(handler: F) -> HidppClient<MockTransport>
    where
        F: FnMut(&Report) -> Result<Report, HidppError> + Send + 'static,
    {
        let mut client = HidppClient::new(MockTransport::new(handler), DEVICE_INDEX_DIRECT);
        client.features_mut().insert_version(FEATURE_ID, 6, 1);
        client
    }

    fn list_reply(params: Vec<u8>) -> impl FnMut(&Report) -> Result<Report, HidppError> {
        move |req| {
            assert_eq!(req.function_id(), 1);
            req.reply(&params)
        }
    }

    #[test]
    fn reads_sensor_count() {
        let mut client = client(|req| {
            assert_eq!(req.function_id(), 0);
            req.reply(&[1])
        });
        assert_eq!(AdjustableDpi::sensor_count(&mut client).unwrap(), 1);
    }

    #[test]
    fn expands_dpi_list_with_range_entry() {
        let mut client = client(|req| {
            assert_eq!(req.function_id(), 1);
            assert_eq!(req.params()[0], 0);
            // sensor 0, literal 100, literal 200, range step 50 up to 400, terminator
            let mut params = vec![0x00];
            params.extend_from_slice(&100u16.to_be_bytes());
            params.extend_from_slice(&200u16.to_be_bytes());
            params.extend_from_slice(&(0xE000u16 | 50).to_be_bytes());
            params.extend_from_slice(&400u16.to_be_bytes());
            params.extend_from_slice(&0u16.to_be_bytes());
            req.reply(&params)
        });
        let list = AdjustableDpi::sensor_dpi_list(&mut client, 0).unwrap();
        assert_eq!(list, vec![100, 200, 250, 300, 350, 400]);
    }

    #[test]
    fn keeps_off_grid_range_endpoint_and_sorts_deduplicates() {
        // Literal 100, literal 200, range step 400 up to 1500, duplicate 500,
        // duplicate 200 in reverse order -> sorted deduplicated result that
        // still contains the off-grid 1500 endpoint.
        let mut params = vec![0x00];
        params.extend_from_slice(&100u16.to_be_bytes());
        params.extend_from_slice(&(0xE000u16 | 400).to_be_bytes());
        params.extend_from_slice(&1500u16.to_be_bytes());
        params.extend_from_slice(&500u16.to_be_bytes());
        params.extend_from_slice(&200u16.to_be_bytes());
        params.extend_from_slice(&0u16.to_be_bytes());
        let mut client = client(list_reply(params));
        let list = AdjustableDpi::sensor_dpi_list(&mut client, 0).unwrap();
        assert_eq!(list, vec![100, 200, 500, 900, 1300, 1500]);
    }

    #[test]
    fn rejects_dpi_list_for_another_sensor() {
        let mut client = client(list_reply(vec![1, 0x00, 0x64, 0, 0]));
        let err = AdjustableDpi::sensor_dpi_list(&mut client, 0).unwrap_err();
        assert!(
            format!("{err}").contains("echoed sensor 1 instead of 0"),
            "{err}"
        );
    }

    #[test]
    fn rejects_malformed_dpi_list_ranges() {
        let cases: [(&str, Vec<u8>); 4] = [
            ("no preceding value", vec![0, 0xE0, 0x01, 0x01, 0xF4, 0, 0]),
            (
                "step zero",
                vec![0, 0x00, 0x64, 0xE0, 0x00, 0x01, 0xF4, 0, 0],
            ),
            (
                "missing end",
                vec![0, 0x00, 0x64, 0xE0, 0x01],
            ),
            (
                "marker as end",
                vec![0, 0x00, 0x64, 0xE0, 0x01, 0xE0, 0x02, 0, 0],
            ),
        ];
        for (name, params) in cases {
            let mut client = client(list_reply(params));
            let err = AdjustableDpi::sensor_dpi_list(&mut client, 0).unwrap_err();
            assert!(matches!(err, HidppError::InvalidData(_)), "{name}: {err}");
        }
        // End below the preceding value.
        let mut client = client(list_reply(vec![
            0, 0x00, 0x64, 0xE0, 0xC8, 0x00, 0x32, 0, 0,
        ]));
        assert!(
            AdjustableDpi::sensor_dpi_list(&mut client, 0).is_err(),
            "end below previous literal must be rejected"
        );
    }

    #[test]
    fn accepts_full_dpi_list_without_terminator() {
        // A full 16-byte long reply: sensor echo plus seven entries and one
        // filler byte, so there is no 0x0000 terminator anywhere.
        let mut params = vec![0u8];
        for value in [700u16, 100, 600, 200, 500, 300, 400] {
            params.extend_from_slice(&value.to_be_bytes());
        }
        params.push(0xFF);
        assert_eq!(params.len(), 16);
        let mut client = client(move |req| {
            assert_eq!(req.function_id(), 1);
            req.reply_long(&params)
        });
        let list = AdjustableDpi::sensor_dpi_list(&mut client, 0).unwrap();
        assert_eq!(list, vec![100, 200, 300, 400, 500, 600, 700]);
    }

    #[test]
    fn reads_and_sets_sensor_dpi_big_endian() {
        let mut client = client(|req| match req.function_id() {
            2 => {
                assert_eq!(req.params()[0], 1);
                // sensor 1, current 0x0C80 (3200), default 0x0640 (1600)
                req.reply(&[1, 0x0C, 0x80, 0x06, 0x40])
            }
            3 => req.reply(&[]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        let dpi = AdjustableDpi::sensor_dpi(&mut client, 1).unwrap();
        assert_eq!(
            dpi,
            SensorDpi {
                sensor: 1,
                current: 3200,
                default: Some(1600),
            }
        );

        AdjustableDpi::set_sensor_dpi(&mut client, 1, 0x0C80).unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(request.id, ReportId::Long);
        assert_eq!(request.function_id(), 3);
        assert_eq!(&request.params()[..3], &[1, 0x0C, 0x80]);
        assert!(
            request.params()[3..].iter().all(|byte| *byte == 0),
            "long report pads the DPI level and reserved bytes with zero"
        );
    }

    #[test]
    fn sensor_dpi_version_zero_has_no_default() {
        let mut client = client(|req| {
            assert_eq!(req.function_id(), 2);
            // Version 0 firmware replies with sensor echo and current only,
            // even if the remaining bytes of the report are zero/stale.
            req.reply_long(&[1, 0x0C, 0x80, 0x06, 0x40, 0, 0, 0])
        });
        client.features_mut().insert_version(FEATURE_ID, 6, 0);
        let dpi = AdjustableDpi::sensor_dpi(&mut client, 1).unwrap();
        assert_eq!(
            dpi,
            SensorDpi {
                sensor: 1,
                current: 3200,
                default: None,
            }
        );

        let mut short = self::client(move |req: &Report| {
            assert_eq!(req.function_id(), 2);
            req.reply_short(&[0, 0x03, 0x20])
        });
        short.features_mut().insert_version(FEATURE_ID, 6, 0);
        let dpi = AdjustableDpi::sensor_dpi(&mut short, 0).unwrap();
        assert_eq!(dpi.current, 800);
        assert_eq!(dpi.default, None);
    }

    #[test]
    fn sensor_dpi_version_one_zero_default_is_none() {
        let mut client = client(|req| {
            assert_eq!(req.function_id(), 2);
            // Version 1 with default value 0: the sensor reports no default.
            req.reply(&[0, 0x03, 0x20, 0x00, 0x00])
        });
        let dpi = AdjustableDpi::sensor_dpi(&mut client, 0).unwrap();
        assert_eq!(
            dpi,
            SensorDpi {
                sensor: 0,
                current: 800,
                default: None,
            }
        );
    }

    #[test]
    fn sensor_dpi_version_one_missing_default_field_is_none() {
        let mut client = client(|req| {
            assert_eq!(req.function_id(), 2);
            req.reply_short(&[0, 0x03, 0x20])
        });
        let dpi = AdjustableDpi::sensor_dpi(&mut client, 0).unwrap();
        assert_eq!(dpi.current, 800);
        assert_eq!(dpi.default, None);
    }

    #[test]
    fn sensor_dpi_rejects_wrong_sensor_echo() {
        let mut client = client(|req| {
            assert_eq!(req.function_id(), 2);
            req.reply_short(&[7, 0x03, 0x20])
        });
        let err = AdjustableDpi::sensor_dpi(&mut client, 0).unwrap_err();
        assert!(
            format!("{err}").contains("echoed sensor 7 instead of 0"),
            "{err}"
        );
    }

    #[test]
    fn empty_dpi_list_terminates_immediately() {
        let mut client = client(|req| req.reply(&[0, 0, 0]));
        assert_eq!(
            AdjustableDpi::sensor_dpi_list(&mut client, 0).unwrap(),
            Vec::<u16>::new()
        );
    }
}

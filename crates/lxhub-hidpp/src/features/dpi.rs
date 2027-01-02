//! HID++ 2.0 feature 0x2201 – AdjustableDpi.
//!
//! Functions: 0 `getSensorCount()`, 1 `getSensorDpiList(sensor)`,
//! 2 `getSensorDpi(sensor)`, 3 `setSensorDpi(sensor, dpi)`.
//!
//! DPI values on the wire are 16-bit big-endian. A DPI list reply starts with
//! the sensor index echoed in byte 0 followed by big-endian `u16` entries:
//! `0x0000` terminates the list; a value with the top three bits set (`0xE000`
//! marker, low 13 bits = step) is followed by a `u16` end value and expands the
//! arithmetic range from the previous entry up to that end value.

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
const MAX_DPI_ENTRIES: usize = 1024;

/// Current and default DPI of a sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensorDpi {
    pub sensor: u8,
    pub current: u16,
    pub default: u16,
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

    /// `getSensorDpiList(sensor)` – expanded list of supported DPI values.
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
                "AdjustableDpi.getSensorDpiList echoed sensor {} instead of {sensor}",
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
                        HidppError::InvalidData("DPI list range entry has no end value".into())
                    })?;
                let previous = *values.last().ok_or_else(|| {
                    HidppError::InvalidData("DPI list range entry has no preceding value".into())
                })?;
                if step == 0 || end < previous {
                    return Err(HidppError::InvalidData(format!(
                        "invalid DPI list range (step {step}, end {end})"
                    )));
                }
                let mut next = u32::from(previous) + u32::from(step);
                while next <= u32::from(end) && values.len() < MAX_DPI_ENTRIES {
                    values.push(next as u16);
                    next += u32::from(step);
                }
                cursor += 4;
            } else {
                values.push(value);
                cursor += 2;
            }
        }
        Ok(values)
    }

    /// `getSensorDpi(sensor)`.
    pub fn sensor_dpi<T: Transport>(
        client: &mut HidppClient<T>,
        sensor: u8,
    ) -> Result<SensorDpi, HidppError> {
        let reply = client.request_feature_short(FEATURE_ID, FN_GET_SENSOR_DPI, &[sensor, 0, 0])?;
        let params = reply.params();
        crate::diag::debug_line(
            "0x2201",
            &format!(
                "getSensorDpi(sensor={sensor}) reply report={} raw={}",
                match reply.id {
                    crate::framing::ReportId::Short => "short",
                    crate::framing::ReportId::Long => "long",
                },
                crate::diag::hex(params)
            ),
        );
        require_params(params, 5, "AdjustableDpi.getSensorDpi")?;
        Ok(SensorDpi {
            sensor: params[0],
            current: be_u16(params, 1)?,
            default: be_u16(params, 3)?,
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
        client.features_mut().insert(FEATURE_ID, 6);
        client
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
                default: 1600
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
    fn empty_dpi_list_terminates_immediately() {
        let mut client = client(|req| req.reply(&[0, 0, 0]));
        assert_eq!(
            AdjustableDpi::sensor_dpi_list(&mut client, 0).unwrap(),
            Vec::<u16>::new()
        );
    }
}

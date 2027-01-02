//! HID++ 2.0 feature 0x2202 – ExtendedAdjustableDpi.
//!
//! Functions implemented: 0 `getSensorCount()`, 1 `getSensorCapabilities(sensor)`,
//! 2 `getSensorDpiRanges(sensor, direction, page)`, 3 `getSensorDpiList(sensor,
//! direction, page)`, 5 `getSensorDpiParameters(sensor)`, 6
//! `setSensorDpiParameters(sensor, dpiX, dpiY, lod)`.
//!
//! Wire facts this module relies on:
//! - functions 0, 1, 2, 3 and 5 use short (`0x10`) requests; function 6 uses a
//!   long (`0x11`) request whose first six parameter bytes are `sensor`, `dpiX`
//!   (big-endian), `dpiY` (big-endian) and `lod`, with bytes 6..15 zero;
//! - `getSensorDpiParameters` (function 5) must be answered with a long report:
//!   byte 0 echoes the sensor, bytes 1..3 current X, 3..5 default X, 5..7
//!   current Y, 7..9 default Y and byte 9 the lift-off distance (0 = no
//!   support, 1..3 = low/medium/high);
//! - every per-sensor reply echoes the sensor index in byte 0;
//! - DPI values are big-endian 16-bit; capability bit 0 enables independent Y
//!   and bit 1 enables lift-off distance control;
//! - range pages carry three echo bytes followed by 13 bytes of a big-endian
//!   word stream terminated by `0x0000`; a word with the top three bits set is
//!   a step marker whose start is the previous literal and whose end is the
//!   next literal.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::{be_u16, require_params};
use crate::framing::ReportId;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x2202;

const FN_GET_SENSOR_COUNT: u8 = 0;
const FN_GET_SENSOR_CAPABILITIES: u8 = 1;
const FN_GET_SENSOR_DPI_RANGES: u8 = 2;
const FN_GET_SENSOR_DPI_LIST: u8 = 3;
const FN_GET_SENSOR_DPI_PARAMETERS: u8 = 5;
const FN_SET_SENSOR_DPI_PARAMETERS: u8 = 6;

const MAX_RANGE_PAGES: u8 = 16;
const STEP_MARKER_MASK: u16 = 0b111 << 13;
const MAX_DPI_VALUES: usize = 4096;

/// Current and default DPI parameters of an extended sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtendedDpiReading {
    pub sensor: u8,
    pub dpi_x: u16,
    pub default_dpi_x: u16,
    pub dpi_y: u16,
    pub default_dpi_y: u16,
    pub lod: u8,
}

/// Per-sensor capability bits and DPI level count from `getSensorCapabilities`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DpiSensorCaps {
    pub sensor: u8,
    pub dpi_level_count: u8,
    pub capabilities: u8,
}

impl DpiSensorCaps {
    pub const DPI_Y: u8 = 1 << 0;
    pub const LOD: u8 = 1 << 1;
    pub const CALIBRATION: u8 = 1 << 2;
    pub const PROFILE: u8 = 1 << 3;

    pub fn has_dpi_y(&self) -> bool {
        self.capabilities & Self::DPI_Y != 0
    }

    pub fn has_lod(&self) -> bool {
        self.capabilities & Self::LOD != 0
    }
}

/// Parameters for `setSensorDpiParameters`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensorDpiWrite {
    pub sensor: u8,
    pub dpi_x: u16,
    pub dpi_y: u16,
    pub lod: u8,
}

impl SensorDpiWrite {
    /// Builds the six-byte write payload with capability-gated fields zeroed.
    ///
    /// The protocol requires `dpi_y = 0` when the sensor has no independent Y
    /// axis and `lod = 0` when it has no lift-off control. The capability bits,
    /// not the values a previous read returned, decide which fields may carry
    /// data.
    pub fn from_capabilities(
        capabilities: &DpiSensorCaps,
        sensor: u8,
        dpi_x: u16,
        dpi_y: u16,
        lod: u8,
    ) -> Self {
        Self {
            sensor,
            dpi_x,
            dpi_y: if capabilities.has_dpi_y() { dpi_y } else { 0 },
            lod: if capabilities.has_lod() { lod } else { 0 },
        }
    }
}

/// Lift-off distance values (0 means the sensor has no lift-off control).
pub const LIFT_OFF_NONE: u8 = 0;
pub const LIFT_OFF_LOW: u8 = 1;
pub const LIFT_OFF_MEDIUM: u8 = 2;
pub const LIFT_OFF_HIGH: u8 = 3;
pub const MAX_LIFT_OFF: u8 = LIFT_OFF_HIGH;

/// One DPI range reported by `getSensorDpiRanges`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtendedDpiRange {
    Fixed(u16),
    Stepped { from: u16, to: u16, step: u16 },
}

impl ExtendedDpiRange {
    /// Expands fixed values and inclusive stepped ranges.
    pub fn expand(ranges: &[Self]) -> Result<Vec<u16>, HidppError> {
        let mut values = Vec::new();
        for &range in ranges {
            match range {
                Self::Fixed(value) => {
                    if value != 0 {
                        values.push(value);
                    }
                }
                Self::Stepped { from, to, step } => {
                    if step == 0 || to < from {
                        return Err(HidppError::InvalidData(format!(
                            "invalid DPI range (from {from}, to {to}, step {step})"
                        )));
                    }
                    let mut value = from;
                    while value <= to {
                        values.push(value);
                        if values.len() >= MAX_DPI_VALUES {
                            return Err(HidppError::InvalidData(
                                "DPI range expansion exceeded the supported value limit".into(),
                            ));
                        }
                        match value.checked_add(step) {
                            Some(next) if next > to => break,
                            Some(next) => value = next,
                            None => break,
                        }
                    }
                    if values.last() != Some(&to) {
                        values.push(to);
                    }
                }
            }
        }
        values.sort_unstable();
        values.dedup();
        Ok(values)
    }
}

/// Handler namespace for feature 0x2202.
pub struct ExtendedAdjustableDpi;

impl ExtendedAdjustableDpi {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getSensorCount` (function 0, short request).
    pub fn count<T: Transport>(client: &mut HidppClient<T>) -> Result<u8, HidppError> {
        let reply = client.request_feature_short(FEATURE_ID, FN_GET_SENSOR_COUNT, &[0, 0, 0])?;
        crate::diag::debug_line(
            "0x2202",
            &format!(
                "getSensorCount reply raw={}",
                crate::diag::hex(reply.params())
            ),
        );
        reply.params().first().copied().ok_or_else(|| {
            HidppError::InvalidData("ExtendedAdjustableDpi.getSensorCount reply is empty".into())
        })
    }

    /// `getSensorCapabilities` (function 1, short request).
    pub fn capabilities<T: Transport>(
        client: &mut HidppClient<T>,
        sensor: u8,
    ) -> Result<DpiSensorCaps, HidppError> {
        let reply = client.request_feature_short(
            FEATURE_ID,
            FN_GET_SENSOR_CAPABILITIES,
            &[sensor, 0, 0],
        )?;
        let params = reply.params();
        crate::diag::debug_line(
            "0x2202",
            &format!(
                "getSensorCapabilities(sensor={sensor}) reply raw={}",
                crate::diag::hex(params)
            ),
        );
        require_params(params, 3, "ExtendedAdjustableDpi.getSensorCapabilities")?;
        expect_sensor(params, sensor)?;
        Ok(DpiSensorCaps {
            sensor: params[0],
            dpi_level_count: params[1],
            capabilities: params[2],
        })
    }

    /// Reads every page of `getSensorDpiRanges` until the `0x0000` terminator.
    pub fn ranges<T: Transport>(
        client: &mut HidppClient<T>,
        sensor: u8,
        direction: u8,
    ) -> Result<Vec<ExtendedDpiRange>, HidppError> {
        let mut stream = Vec::new();
        for page in 0..MAX_RANGE_PAGES {
            let reply = client.request_feature_short(
                FEATURE_ID,
                FN_GET_SENSOR_DPI_RANGES,
                &[sensor, direction, page],
            )?;
            let params = reply.params();
            crate::diag::debug_line(
                "0x2202",
                &format!(
                    "getSensorDpiRanges(sensor={sensor}, direction={direction}, page={page}) reply report={} raw={}",
                    report_kind(reply.id),
                    crate::diag::hex(params)
                ),
            );
            require_params(params, 3, "ExtendedAdjustableDpi.getSensorDpiRanges")?;
            if params[0] != sensor || params[1] != direction || params[2] != page {
                return Err(HidppError::InvalidData(format!(
                    "ExtendedAdjustableDpi.getSensorDpiRanges page echo mismatch (sensor {}, direction {}, page {})",
                    params[0], params[1], params[2]
                )));
            }
            // A long reply carries 16 payload bytes: three echo bytes and 13
            // bytes of the range stream, which may split a word at the page
            // boundary. A short reply carries no stream bytes.
            stream.extend_from_slice(params.get(3..16).unwrap_or(&[]));
            if terminated_word_len(&stream).is_some() {
                return parse_dpi_ranges(&stream);
            }
        }
        Err(HidppError::InvalidData(
            "ExtendedAdjustableDpi.getSensorDpiRanges list is not terminated".into(),
        ))
    }

    /// Expanded supported DPI values for the horizontal axis of `sensor`.
    pub fn supported_values<T: Transport>(
        client: &mut HidppClient<T>,
        sensor: u8,
    ) -> Result<Vec<u16>, HidppError> {
        let ranges = Self::ranges(client, sensor, 0)?;
        ExtendedDpiRange::expand(&ranges)
    }

    /// `getSensorDpiList` (function 3, short request).
    pub fn list<T: Transport>(
        client: &mut HidppClient<T>,
        sensor: u8,
        direction: u8,
    ) -> Result<Vec<u16>, HidppError> {
        let reply = client.request_feature_short(
            FEATURE_ID,
            FN_GET_SENSOR_DPI_LIST,
            &[sensor, direction, 0],
        )?;
        let params = reply.params();
        crate::diag::debug_line(
            "0x2202",
            &format!(
                "getSensorDpiList(sensor={sensor}, direction={direction}) reply raw={}",
                crate::diag::hex(params)
            ),
        );
        require_params(params, 2, "ExtendedAdjustableDpi.getSensorDpiList")?;
        expect_sensor(params, sensor)?;
        if params[1] != direction {
            return Err(HidppError::InvalidData(format!(
                "ExtendedAdjustableDpi.getSensorDpiList direction echo mismatch (expected {direction}, got {})",
                params[1]
            )));
        }
        let mut values = Vec::new();
        let mut cursor = 2;
        while cursor + 1 < params.len() {
            let value = u16::from_be_bytes([params[cursor], params[cursor + 1]]);
            if value == 0 {
                break;
            }
            if value & STEP_MARKER_MASK == STEP_MARKER_MASK {
                return Err(HidppError::InvalidData(format!(
                    "ExtendedAdjustableDpi.getSensorDpiList entry 0x{value:04x} is a range marker"
                )));
            }
            values.push(value);
            cursor += 2;
        }
        values.sort_unstable();
        values.dedup();
        Ok(values)
    }

    /// `getSensorDpiParameters` (function 5, short request, long reply).
    ///
    /// Reply layout: `sensor` (1 byte), current X, default X, current Y,
    /// default Y (four big-endian u16 values) and LOD (byte 9). A short reply
    /// is rejected because it cannot carry the ten parameter bytes.
    pub fn parameters<T: Transport>(
        client: &mut HidppClient<T>,
        sensor: u8,
    ) -> Result<ExtendedDpiReading, HidppError> {
        let reply = client.request_feature_short(
            FEATURE_ID,
            FN_GET_SENSOR_DPI_PARAMETERS,
            &[sensor, 0, 0],
        )?;
        let params = reply.params();
        crate::diag::debug_line(
            "0x2202",
            &format!(
                "getSensorDpiParameters(sensor={sensor}) reply report={} raw={}",
                report_kind(reply.id),
                crate::diag::hex(params)
            ),
        );
        if reply.id != ReportId::Long {
            return Err(HidppError::InvalidData(
                "ExtendedAdjustableDpi.getSensorDpiParameters reply must be a long report".into(),
            ));
        }
        require_params(params, 10, "ExtendedAdjustableDpi.getSensorDpiParameters")?;
        expect_sensor(params, sensor)?;
        let lod = params[9];
        if lod > MAX_LIFT_OFF {
            return Err(HidppError::InvalidData(format!(
                "ExtendedAdjustableDpi.getSensorDpiParameters reported unsupported LOD 0x{lod:02x}"
            )));
        }
        let reading = ExtendedDpiReading {
            sensor: params[0],
            dpi_x: be_u16(params, 1)?,
            default_dpi_x: be_u16(params, 3)?,
            dpi_y: be_u16(params, 5)?,
            default_dpi_y: be_u16(params, 7)?,
            lod,
        };
        crate::diag::debug_line(
            "0x2202",
            &format!(
                "getSensorDpiParameters decoded sensor={} dpiX={} defaultX={} dpiY={} defaultY={} lod={}",
                reading.sensor,
                reading.dpi_x,
                reading.default_dpi_x,
                reading.dpi_y,
                reading.default_dpi_y,
                reading.lod
            ),
        );
        Ok(reading)
    }

    /// `setSensorDpiParameters` (function 6, long request).
    ///
    /// Payload bytes 0..6 are `sensor`, `dpi_x` BE, `dpi_y` BE and `lod`; the
    /// remaining ten bytes are zero. The reply must echo the sensor index.
    pub fn write_parameters<T: Transport>(
        client: &mut HidppClient<T>,
        write: &SensorDpiWrite,
    ) -> Result<(), HidppError> {
        if write.dpi_x == 0 || write.dpi_x > 57_343 {
            return Err(HidppError::InvalidData(format!(
                "DPI {} is outside the 1..=57343 protocol range",
                write.dpi_x
            )));
        }
        if write.lod > MAX_LIFT_OFF {
            return Err(HidppError::InvalidData(format!(
                "LOD {} is outside the 0..=3 protocol range",
                write.lod
            )));
        }
        let mut params = [0u8; 16];
        params[0] = write.sensor;
        params[1..3].copy_from_slice(&write.dpi_x.to_be_bytes());
        params[3..5].copy_from_slice(&write.dpi_y.to_be_bytes());
        params[5] = write.lod;
        crate::diag::debug_line(
            "0x2202",
            &format!(
                "setSensorDpiParameters request sensor={} dpiX={} dpiY={} lod={} raw_payload={}",
                write.sensor,
                write.dpi_x,
                write.dpi_y,
                write.lod,
                crate::diag::hex(&params)
            ),
        );
        let reply =
            client.request_feature_long(FEATURE_ID, FN_SET_SENSOR_DPI_PARAMETERS, &params)?;
        let reply_params = reply.params();
        crate::diag::debug_line(
            "0x2202",
            &format!(
                "setSensorDpiParameters reply raw={}",
                crate::diag::hex(reply_params)
            ),
        );
        expect_sensor(reply_params, write.sensor)?;
        Ok(())
    }
}

fn report_kind(id: ReportId) -> &'static str {
    match id {
        ReportId::Short => "short",
        ReportId::Long => "long",
    }
}

fn expect_sensor(params: &[u8], sensor: u8) -> Result<(), HidppError> {
    if params.first().copied() == Some(sensor) {
        Ok(())
    } else {
        Err(HidppError::InvalidData(format!(
            "ExtendedAdjustableDpi reply echoed sensor {} instead of {sensor}",
            params.first().copied().unwrap_or(0xFF)
        )))
    }
}

fn terminated_word_len(stream: &[u8]) -> Option<usize> {
    let mut offset = 0;
    while offset + 1 < stream.len() {
        if stream[offset] == 0 && stream[offset + 1] == 0 {
            return Some(offset);
        }
        offset += 2;
    }
    None
}

fn parse_dpi_ranges(stream: &[u8]) -> Result<Vec<ExtendedDpiRange>, HidppError> {
    let len = terminated_word_len(stream).ok_or_else(|| {
        HidppError::InvalidData("ExtendedAdjustableDpi DPI range list is not terminated".into())
    })?;
    parse_range_words(&stream[..len])
}

fn parse_range_words(stream: &[u8]) -> Result<Vec<ExtendedDpiRange>, HidppError> {
    let mut ranges = Vec::new();
    let mut previous = None;
    let mut previous_ended_range = false;
    let mut offset = 0;
    while offset + 1 < stream.len() {
        let word = u16::from_be_bytes([stream[offset], stream[offset + 1]]);
        if word >= STEP_MARKER_MASK {
            let step = word & !STEP_MARKER_MASK;
            let from = previous.ok_or_else(|| {
                HidppError::InvalidData(
                    "ExtendedAdjustableDpi DPI range marker has no preceding value".into(),
                )
            })?;
            if step == 0 || offset + 3 >= stream.len() {
                return Err(HidppError::InvalidData(
                    "ExtendedAdjustableDpi DPI range marker is malformed".into(),
                ));
            }
            let to = u16::from_be_bytes([stream[offset + 2], stream[offset + 3]]);
            if to >= STEP_MARKER_MASK || to < from {
                return Err(HidppError::InvalidData(
                    "ExtendedAdjustableDpi DPI range endpoints are invalid".into(),
                ));
            }
            ranges.push(ExtendedDpiRange::Stepped { from, to, step });
            previous = Some(to);
            previous_ended_range = true;
            offset += 4;
        } else {
            if let Some(value) = previous
                && !previous_ended_range
            {
                ranges.push(ExtendedDpiRange::Fixed(value));
            }
            previous = Some(word);
            previous_ended_range = false;
            offset += 2;
        }
    }
    if let Some(value) = previous
        && !previous_ended_range
    {
        ranges.push(ExtendedDpiRange::Fixed(value));
    }
    if ranges.is_empty() {
        return Err(HidppError::InvalidData(
            "ExtendedAdjustableDpi DPI range list is empty".into(),
        ));
    }
    Ok(ranges)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::HidppClient;
    use crate::error::HidppError;
    use crate::framing::{DEVICE_INDEX_DIRECT, Report};
    use crate::transport::MockTransport;

    fn client<F>(handler: F) -> HidppClient<MockTransport>
    where
        F: FnMut(&Report) -> Result<Report, HidppError> + Send + 'static,
    {
        let mut client = HidppClient::new(MockTransport::new(handler), DEVICE_INDEX_DIRECT);
        client.features_mut().insert(FEATURE_ID, 7);
        client
    }

    #[test]
    fn expands_g502x_stepped_ranges() {
        let ranges = parse_range_words(&[
            0x00, 0x64, 0xE0, 0x01, 0x00, 0xC8, 0xE0, 0x02, 0x01, 0xF4, 0xE0, 0x05, 0x03, 0xE8,
            0xE0, 0x0A, 0x07, 0xD0, 0xE0, 0x14, 0x13, 0x88, 0xE0, 0x32, 0x27, 0x10, 0xE0, 0x64,
            0x4E, 0x20, 0xE0, 0x7D, 0x7D, 0x00, 0xE0, 0xC8, 0xAB, 0xE0, 0x00, 0x00,
        ])
        .unwrap();
        let values = ExtendedDpiRange::expand(&ranges).unwrap();
        assert_eq!(values[0], 100);
        assert!(values.contains(&250));
        assert!(values.contains(&1600));
        assert!(values.contains(&3000));
        assert_eq!(*values.last().unwrap(), 44000);
        assert!(!values.contains(&251));
    }

    #[test]
    fn parses_capabilities_and_parameters_in_big_endian_order() {
        let mut client = client(|req| match req.function_id() {
            1 => {
                assert_eq!(req.id, ReportId::Short);
                assert_eq!(&req.params()[..1], &[0]);
                req.reply(&[0, 5, 0x0D])
            }
            5 => {
                assert_eq!(req.id, ReportId::Short);
                assert_eq!(&req.params()[..1], &[0]);
                // sensor 0; current X 1600, default X 1600, current Y 1600,
                // default Y 0xFFFF, LOD 0 (unsupported on this sensor).
                req.reply(&[0, 0x06, 0x40, 0x06, 0x40, 0x06, 0x40, 0xFF, 0xFF, 0])
            }
            6 => req.reply(&[0]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        let caps = ExtendedAdjustableDpi::capabilities(&mut client, 0).unwrap();
        assert_eq!(caps.dpi_level_count, 5);
        assert_eq!(caps.capabilities, 0x0D);
        assert!(caps.has_dpi_y());
        assert!(!caps.has_lod());
        let reading = ExtendedAdjustableDpi::parameters(&mut client, 0).unwrap();
        assert_eq!(reading.dpi_x, 1600);
        assert_eq!(reading.default_dpi_x, 1600);
        assert_eq!(reading.dpi_y, 1600);
        assert_eq!(reading.default_dpi_y, 0xFFFF);
        assert_eq!(reading.lod, LIFT_OFF_NONE);

        let write = SensorDpiWrite::from_capabilities(&caps, 0, 3000, 3000, reading.lod);
        ExtendedAdjustableDpi::write_parameters(&mut client, &write).unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(request.id, ReportId::Long);
        assert_eq!(request.function_id(), 6);
        assert_eq!(&request.params()[..6], &[0, 0x0B, 0xB8, 0x0B, 0xB8, 0]);
        assert_eq!(request.params().len(), 16);
        assert!(request.params()[6..].iter().all(|byte| *byte == 0));
    }

    #[test]
    fn rejects_unsupported_lod_and_short_parameter_reply() {
        let mut bad_lod = client(|req| match req.function_id() {
            5 => req.reply_long(&[0, 0x06, 0x40, 0x06, 0x40, 0x06, 0x40, 0xFF, 0xFF, 0xFF]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        assert!(ExtendedAdjustableDpi::parameters(&mut bad_lod, 0).is_err());

        let mut short = client(|req| match req.function_id() {
            5 => req.reply_short(&[0, 0x06]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        assert!(
            ExtendedAdjustableDpi::parameters(&mut short, 0).is_err(),
            "a short getSensorDpiParameters reply cannot hold ten parameter bytes"
        );
    }

    /// Exercises the wire exchanges captured from a G502 X LIGHTSPEED: feature
    /// 0x2202 at index 7, sensor count 1, four 16-byte range pages and a long
    /// DPI-parameters reply. Requests are short and replies long.
    #[test]
    fn decodes_g502x_lightspeed_replies() {
        let pages: [[u8; 16]; 4] = [
            [
                0, 0, 0, 0x00, 0x64, 0xE0, 0x01, 0x00, 0xC8, 0xE0, 0x02, 0x01, 0xF4, 0xE0, 0x05,
                0x03,
            ],
            [
                0, 0, 1, 0xE8, 0xE0, 0x0A, 0x07, 0xD0, 0xE0, 0x14, 0x13, 0x88, 0xE0, 0x32, 0x27,
                0x10,
            ],
            [
                0, 0, 2, 0xE0, 0x64, 0x4E, 0x20, 0xE0, 0x7D, 0x7D, 0x00, 0xE0, 0xC8, 0xAB, 0xE0,
                0x00,
            ],
            [0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0],
        ];
        let mut client = client(move |req| match req.function_id() {
            0 => {
                assert_eq!(req.id, ReportId::Short);
                assert_eq!(req.params(), &[0, 0, 0]);
                req.reply_long(&[1])
            }
            2 => {
                assert_eq!(req.id, ReportId::Short);
                let page = usize::from(req.params()[2]);
                req.reply_long(&pages[page])
            }
            5 => {
                assert_eq!(req.id, ReportId::Short);
                assert_eq!(req.params(), &[0, 0, 0]);
                req.reply_long(&[
                    0, 0x06, 0x40, 0x06, 0x40, 0x06, 0x40, 0xFF, 0xFF, 0, 0, 0, 0, 0, 0, 0,
                ])
            }
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });

        assert_eq!(ExtendedAdjustableDpi::count(&mut client).unwrap(), 1);
        let reading = ExtendedAdjustableDpi::parameters(&mut client, 0).unwrap();
        assert_eq!((reading.dpi_x, reading.default_dpi_x), (1600, 1600));
        assert_eq!((reading.dpi_y, reading.lod), (1600, 0));
        let values = ExtendedAdjustableDpi::supported_values(&mut client, 0).unwrap();
        assert_eq!(values.first().copied(), Some(100));
        assert_eq!(values.last().copied(), Some(44000));
        assert!(values.contains(&1600));
        assert!(values.contains(&3000));
        assert!(!values.contains(&251));

        let request = client.transport().last_written().unwrap();
        assert_eq!(request.id, ReportId::Short);
        assert_eq!(request.feature_index, 7);
        assert_eq!(request.function_id(), 2);
        assert_eq!(&request.params()[..3], &[0, 0, 3]);
        assert_eq!(request.to_bytes().len(), 7);
    }

    #[test]
    fn expands_off_grid_range_endpoint_and_rejects_malformed_ranges() {
        let ranges = parse_range_words(&[
            0x00, 0x64, 0xE1, 0x90, 0x05, 0xDC, 0x00, 0x00,
        ])
        .unwrap();
        let values = ExtendedDpiRange::expand(&ranges).unwrap();
        assert_eq!(values, vec![100, 500, 900, 1300, 1500]);
        // Endpoint with the marker bits set is not a valid range end.
        assert!(
            parse_range_words(&[0x00, 0x64, 0xE0, 0x01, 0xE0, 0x02]).is_err()
        );
        // Marker with step zero or no endpoint.
        assert!(parse_range_words(&[0x00, 0x64, 0xE0, 0x00, 0x01, 0x00]).is_err());
        assert!(parse_range_words(&[0x00, 0x64, 0xE0, 0x01]).is_err());
        // Marker with no preceding value.
        assert!(parse_range_words(&[0xE0, 0x01, 0x01, 0x00]).is_err());
    }

    #[test]
    fn list_sorts_deduplicates_and_accepts_full_reply_without_terminator() {
        let full: Vec<u8> = {
            let mut params = vec![0u8, 0u8];
            for value in [700u16, 100, 600, 200, 500, 300, 400] {
                params.extend_from_slice(&value.to_be_bytes());
            }
            assert_eq!(params.len(), 16);
            params
        };
        let mut client = client(move |req| {
            assert_eq!(req.function_id(), 3);
            req.reply_long(&full)
        });
        let values = ExtendedAdjustableDpi::list(&mut client, 0, 0).unwrap();
        assert_eq!(values, vec![100, 200, 300, 400, 500, 600, 700]);

        let mut with_duplicates = self::client(move |req: &Report| {
            assert_eq!(req.function_id(), 3);
            let mut params = vec![0u8, 0u8];
            for value in [400u16, 100, 400, 0] {
                params.extend_from_slice(&value.to_be_bytes());
            }
            req.reply_long(&params)
        });
        let values = ExtendedAdjustableDpi::list(&mut with_duplicates, 0, 0).unwrap();
        assert_eq!(values, vec![100, 400]);
    }

    #[test]
    fn reads_paginated_ranges_until_terminator() {
        let mut client = client(|req| {
            assert_eq!(req.function_id(), 2);
            match req.params()[2] {
                0 => {
                    let mut params = vec![0, 0, 0];
                    params.extend_from_slice(&[0x00, 0x64, 0xE0, 0x01, 0x00, 0xC8]);
                    req.reply(&params)
                }
                1 => {
                    let mut params = vec![0, 0, 1];
                    params.extend_from_slice(&[0x00, 0x00, 0x00, 0x00]);
                    req.reply(&params)
                }
                other => panic!("unexpected page {other}"),
            }
        });
        let ranges = ExtendedAdjustableDpi::ranges(&mut client, 0, 0).unwrap();
        let values = ExtendedDpiRange::expand(&ranges).unwrap();
        assert!(values.contains(&100));
        assert!(values.contains(&200));
        assert_eq!(*values.last().unwrap(), 200);
    }
}

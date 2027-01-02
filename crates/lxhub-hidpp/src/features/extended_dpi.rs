//! HID++ 2.0 feature 0x2202 – ExtendedAdjustableDpi.
//!
//! Functions used here: 0 `getSensorCount()`, 1 `getSensorCapabilities(sensor)`,
//! 2 `getSensorDpiRanges(sensor, direction, page)`, 3 `getSensorDpiList(sensor,
//! direction, page)`, 5 `getSensorDpiParameters(sensor)`, 6
//! `setSensorDpiParameters(sensor, dpiX, dpiY, lod)`.
//!
//! Per-sensor replies echo the sensor index in byte 0. DPI values are big-endian
//! 16-bit values. Range pages are a stream of big-endian words terminated by
//! `0x0000`; a word with the top three bits set (`0xE000 | step`) is a "hyphen"
//! linking the previous literal value to the next literal value in steps of
//! `step`. The wire model follows the public 0x2202 protocol description used
//! by OpenLogi (see NOTICE.md).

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
const HYPHEN_TAG: u16 = 0b111 << 13;
const MAX_DPI_VALUES: usize = 4096;

/// Current and default DPI parameters of an extended sensor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtendedDpiParameters {
    pub sensor: u8,
    pub dpi_x: u16,
    pub default_dpi_x: u16,
    pub dpi_y: u16,
    pub default_dpi_y: u16,
    pub lod: u8,
}

/// Per-sensor capability bits from `getSensorCapabilities`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensorCapabilitiesInfo {
    pub sensor: u8,
    pub dpi_level_count: u8,
    pub capabilities: u8,
}

impl SensorCapabilitiesInfo {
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
pub struct SetDpiParameters {
    pub sensor: u8,
    pub dpi_x: u16,
    pub dpi_y: u16,
    pub lod: u8,
}

impl SetDpiParameters {
    /// Builds a write whose capability-gated fields go out as the wire zero
    /// the spec requires: `dpi_y` is zero without an independent Y axis and
    /// `lod` is `0` (not supported) without lift-off control. The capability
    /// bits decide this, not the values a parameters read happened to return.
    /// Mirrors `SetDpiParameters::for_sensor` in OpenLogi.
    pub fn for_sensor(
        capabilities: &SensorCapabilitiesInfo,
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

/// Lift-off distance values documented by OpenLogi.
pub const LOD_NOT_SUPPORTED: u8 = 0;
pub const LOD_LOW: u8 = 1;
pub const LOD_MEDIUM: u8 = 2;
pub const LOD_HIGH: u8 = 3;
pub const MAX_LOD: u8 = LOD_HIGH;

/// One DPI range reported by `getSensorDpiRanges`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtendedDpiRange {
    Fixed(u16),
    Stepped { from: u16, to: u16, step: u16 },
}

impl ExtendedDpiRange {
    /// Expands fixed values and inclusive stepped ranges in reported order.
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

    pub fn sensor_count<T: Transport>(client: &mut HidppClient<T>) -> Result<u8, HidppError> {
        let reply = client.request_feature_short(FEATURE_ID, FN_GET_SENSOR_COUNT, &[0, 0, 0])?;
        reply.params().first().copied().ok_or_else(|| {
            HidppError::InvalidData("ExtendedAdjustableDpi.getSensorCount reply is empty".into())
        })
    }

    pub fn sensor_capabilities<T: Transport>(
        client: &mut HidppClient<T>,
        sensor: u8,
    ) -> Result<SensorCapabilitiesInfo, HidppError> {
        let reply = client.request_feature_short(
            FEATURE_ID,
            FN_GET_SENSOR_CAPABILITIES,
            &[sensor, 0, 0],
        )?;
        let params = reply.params();
        require_params(params, 3, "ExtendedAdjustableDpi.getSensorCapabilities")?;
        expect_sensor(params, sensor)?;
        Ok(SensorCapabilitiesInfo {
            sensor: params[0],
            dpi_level_count: params[1],
            capabilities: params[2],
        })
    }

    /// Reads every page of `getSensorDpiRanges` until the `0x0000` terminator.
    pub fn sensor_dpi_ranges<T: Transport>(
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
            require_params(params, 3, "ExtendedAdjustableDpi.getSensorDpiRanges")?;
            if params[0] != sensor || params[1] != direction || params[2] != page {
                return Err(HidppError::InvalidData(format!(
                    "ExtendedAdjustableDpi.getSensorDpiRanges page echo mismatch (sensor {}, direction {}, page {})",
                    params[0], params[1], params[2]
                )));
            }
            // A long reply carries 16 payload bytes: 3 echo bytes and 13 bytes
            // of the range stream, split at odd boundaries like the device.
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
    pub fn supported_dpi<T: Transport>(
        client: &mut HidppClient<T>,
        sensor: u8,
    ) -> Result<Vec<u16>, HidppError> {
        let ranges = Self::sensor_dpi_ranges(client, sensor, 0)?;
        ExtendedDpiRange::expand(&ranges)
    }

    /// `getSensorDpiList` (function 3) for sensors that support DPI profiles.
    pub fn sensor_dpi_list<T: Transport>(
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
            values.push(value);
            cursor += 2;
        }
        Ok(values)
    }

    /// Reads the ten DPI parameter bytes from a long reply.
    ///
    /// Byte layout (OpenLogi `get_sensor_dpi_parameters`): `sensor`, current X
    /// (BE), default X (BE), current Y (BE), default Y (BE), LOD. The sensor
    /// index must be echoed and LOD must be one of `0..=3`.
    pub fn sensor_dpi_parameters<T: Transport>(
        client: &mut HidppClient<T>,
        sensor: u8,
    ) -> Result<ExtendedDpiParameters, HidppError> {
        let reply = client.request_feature_short(
            FEATURE_ID,
            FN_GET_SENSOR_DPI_PARAMETERS,
            &[sensor, 0, 0],
        )?;
        if reply.id != ReportId::Long {
            return Err(HidppError::InvalidData(
                "ExtendedAdjustableDpi.getSensorDpiParameters reply must be a long report".into(),
            ));
        }
        let params = reply.params();
        require_params(params, 10, "ExtendedAdjustableDpi.getSensorDpiParameters")?;
        expect_sensor(params, sensor)?;
        let lod = params[9];
        if lod > MAX_LOD {
            return Err(HidppError::InvalidData(format!(
                "ExtendedAdjustableDpi.getSensorDpiParameters reported unsupported LOD 0x{lod:02x}"
            )));
        }
        crate::diag::debug_line(
            "0x2202",
            &format!(
                "getSensorDpiParameters(0) raw={} sensor={} dpiX={} defaultX={} dpiY={} defaultY={} lod={}",
                crate::diag::hex(params),
                params[0],
                be_u16(params, 1)?,
                be_u16(params, 3)?,
                be_u16(params, 5)?,
                be_u16(params, 7)?,
                lod
            ),
        );
        Ok(ExtendedDpiParameters {
            sensor: params[0],
            dpi_x: be_u16(params, 1)?,
            default_dpi_x: be_u16(params, 3)?,
            dpi_y: be_u16(params, 5)?,
            default_dpi_y: be_u16(params, 7)?,
            lod,
        })
    }

    /// Writes X/Y DPI and lift-off distance in one long request:
    /// `[sensor, dpi_x BE, dpi_y BE, lod, 0…]`.
    ///
    /// Callers must pass `dpi_y = 0` when the sensor lacks an independent Y
    /// axis and `lod = 0` when it has no lift-off control
    /// ([`SetDpiParameters::for_sensor`]). The reply must echo the sensor index.
    pub fn set_sensor_dpi_parameters<T: Transport>(
        client: &mut HidppClient<T>,
        sensor: u8,
        dpi_x: u16,
        dpi_y: u16,
        lod: u8,
    ) -> Result<(), HidppError> {
        if dpi_x == 0 || dpi_x > 57_343 {
            return Err(HidppError::InvalidData(format!(
                "DPI {dpi_x} is outside the 1..=57343 protocol range"
            )));
        }
        if lod > MAX_LOD {
            return Err(HidppError::InvalidData(format!(
                "LOD {lod} is outside the 0..=3 protocol range"
            )));
        }
        let mut params = [0u8; 16];
        params[0] = sensor;
        params[1..3].copy_from_slice(&dpi_x.to_be_bytes());
        params[3..5].copy_from_slice(&dpi_y.to_be_bytes());
        params[5] = lod;
        crate::diag::debug_line(
            "0x2202",
            &format!(
                "setSensorDpiParameters(0) raw={} (sensor={sensor} dpiX={dpi_x} dpiY={dpi_y} lod={lod})",
                crate::diag::hex(&params)
            ),
        );
        let reply =
            client.request_feature_long(FEATURE_ID, FN_SET_SENSOR_DPI_PARAMETERS, &params)?;
        let reply_params = reply.params();
        expect_sensor(reply_params, sensor)?;
        Ok(())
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
        if u16::from_be_bytes([stream[offset], stream[offset + 1]]) == 0 {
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
    let mut pending: Option<u16> = None;
    let mut pending_is_range_end = false;
    let mut offset = 0;
    while offset + 1 < stream.len() {
        let value = u16::from_be_bytes([stream[offset], stream[offset + 1]]);
        if value >= HYPHEN_TAG {
            let step = value & !HYPHEN_TAG;
            let from = pending.ok_or_else(|| {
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
            if to >= HYPHEN_TAG || to < from {
                return Err(HidppError::InvalidData(
                    "ExtendedAdjustableDpi DPI range endpoints are invalid".into(),
                ));
            }
            ranges.push(ExtendedDpiRange::Stepped { from, to, step });
            pending = Some(to);
            pending_is_range_end = true;
            offset += 4;
        } else {
            if let Some(previous) = pending
                && !pending_is_range_end
            {
                ranges.push(ExtendedDpiRange::Fixed(previous));
            }
            pending = Some(value);
            pending_is_range_end = false;
            offset += 2;
        }
    }
    if let Some(previous) = pending
        && !pending_is_range_end
    {
        ranges.push(ExtendedDpiRange::Fixed(previous));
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
    fn parses_sensor_capabilities_and_dpi_parameters_big_endian() {
        let mut client = client(|req| match req.function_id() {
            1 => {
                assert_eq!(&req.params()[..1], &[0]);
                req.reply(&[0, 5, 0x0D])
            }
            5 => {
                assert_eq!(&req.params()[..1], &[0]);
                // sensor 0, current X 0x0640 (1600), default 0x0640, Y 0x0640,
                // default Y 0xffff, lod 0 — the exact G502 X LIGHTSPEED reply
                // captured by OpenLogi (fixtures/devices/g502-x-lightspeed-001).
                req.reply(&[0, 0x06, 0x40, 0x06, 0x40, 0x06, 0x40, 0xFF, 0xFF, 0])
            }
            6 => req.reply(&[0]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        let caps = ExtendedAdjustableDpi::sensor_capabilities(&mut client, 0).unwrap();
        assert_eq!(caps.dpi_level_count, 5);
        assert_eq!(caps.capabilities, 0x0D);
        assert!(caps.has_dpi_y());
        assert!(!caps.has_lod());
        let params = ExtendedAdjustableDpi::sensor_dpi_parameters(&mut client, 0).unwrap();
        assert_eq!(params.dpi_x, 1600);
        assert_eq!(params.default_dpi_x, 1600);
        assert_eq!(params.dpi_y, 1600);
        assert_eq!(params.default_dpi_y, 0xFFFF);
        assert_eq!(params.lod, LOD_NOT_SUPPORTED);

        let write = SetDpiParameters::for_sensor(&caps, 0, 3000, 3000, params.lod);
        ExtendedAdjustableDpi::set_sensor_dpi_parameters(
            &mut client,
            write.sensor,
            write.dpi_x,
            write.dpi_y,
            write.lod,
        )
        .unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(request.id, ReportId::Long);
        assert_eq!(request.function_id(), 6);
        assert_eq!(&request.params()[..6], &[0, 0x0B, 0xB8, 0x0B, 0xB8, 0]);
    }

    #[test]
    fn rejects_unsupported_lod_and_short_parameter_reply_like_openlogi() {
        let mut bad_lod = client(|req| match req.function_id() {
            5 => req.reply_long(&[0, 0x06, 0x40, 0x06, 0x40, 0x06, 0x40, 0xFF, 0xFF, 0xFF]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        assert!(ExtendedAdjustableDpi::sensor_dpi_parameters(&mut bad_lod, 0).is_err());

        let mut short = client(|req| match req.function_id() {
            5 => req.reply_short(&[0, 0x06]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        assert!(
            ExtendedAdjustableDpi::sensor_dpi_parameters(&mut short, 0).is_err(),
            "OpenLogi rejects a short getSensorDpiParameters reply"
        );
    }

    /// Replays the real wire capture of a G502 X LIGHTSPEED from OpenLogi
    /// (`fixtures/devices/g502-x-lightspeed-001/cases/dpi-info.json`): feature
    /// 0x2202 is index 7, sensor count 1, parameters reply, and the four range
    /// pages. Requests and replies mirror the captured bytes.
    #[test]
    fn replays_openlogi_g502x_lightspeed_capture() {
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

        assert_eq!(ExtendedAdjustableDpi::sensor_count(&mut client).unwrap(), 1);
        let params = ExtendedAdjustableDpi::sensor_dpi_parameters(&mut client, 0).unwrap();
        assert_eq!((params.dpi_x, params.default_dpi_x), (1600, 1600));
        assert_eq!((params.dpi_y, params.lod), (1600, 0));
        let values = ExtendedAdjustableDpi::supported_dpi(&mut client, 0).unwrap();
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
        let ranges = ExtendedAdjustableDpi::sensor_dpi_ranges(&mut client, 0, 0).unwrap();
        let values = ExtendedDpiRange::expand(&ranges).unwrap();
        assert!(values.contains(&100));
        assert!(values.contains(&200));
        assert_eq!(*values.last().unwrap(), 200);
    }
}

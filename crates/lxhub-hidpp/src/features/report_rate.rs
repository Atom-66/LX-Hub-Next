//! HID++ 2.0 feature 0x8060 – Adjustable Report Rate.
//!
//! Functions: 0 `getReportRateList()` → byte 0 is a bitmask where bit `n`
//! (0-based) marks an interval of `n + 1` milliseconds; 1 `getReportRate()` →
//! byte 0 = current polling interval in ms; 2 `setReportRate(intervalMs)`.
//! Known intervals: 1 ms = 1000 Hz, 2 ms = 500 Hz, 4 ms = 250 Hz, 8 ms = 125 Hz.

use lxhub_core::PollingRate;

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::require_params;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x8060;

const FN_GET_REPORT_RATE_LIST: u8 = 0;
const FN_GET_REPORT_RATE: u8 = 1;
const FN_SET_REPORT_RATE: u8 = 2;

const EXTENDED_FEATURE_ID: u16 = 0x8061;
const FN_GET_ACTUAL_REPORT_RATE_LIST: u8 = 1;
const FN_GET_ACTUAL_REPORT_RATE: u8 = 2;
const FN_SET_ACTUAL_REPORT_RATE: u8 = 3;

/// Connection queried by the extended report-rate feature.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConnectionType {
    Wired = 0,
    GamingWireless = 1,
}

impl ConnectionType {
    pub const fn from_device_index(index: u8) -> Self {
        if index == crate::framing::DEVICE_INDEX_DIRECT {
            ConnectionType::Wired
        } else {
            ConnectionType::GamingWireless
        }
    }

    pub const fn code(self) -> u8 {
        self as u8
    }
}

/// Extended rate codes: `0..=6` correspond to 125, 250, 500, 1000, 2000,
/// 4000 and 8000 Hz.
pub fn extended_rate_to_code(rate: PollingRate) -> u8 {
    match rate {
        PollingRate::Hz125 => 0,
        PollingRate::Hz250 => 1,
        PollingRate::Hz500 => 2,
        PollingRate::Hz1000 => 3,
        PollingRate::Hz2000 => 4,
    }
}

/// Maps an extended rate code to a modeled [`PollingRate`].
pub fn extended_code_to_rate(code: u8) -> Option<PollingRate> {
    match code {
        0 => Some(PollingRate::Hz125),
        1 => Some(PollingRate::Hz250),
        2 => Some(PollingRate::Hz500),
        3 => Some(PollingRate::Hz1000),
        4 => Some(PollingRate::Hz2000),
        _ => None,
    }
}

/// Converts a polling interval in milliseconds to a domain [`PollingRate`].
pub fn interval_ms_to_rate(interval_ms: u8) -> Option<PollingRate> {
    match interval_ms {
        1 => Some(PollingRate::Hz1000),
        2 => Some(PollingRate::Hz500),
        4 => Some(PollingRate::Hz250),
        8 => Some(PollingRate::Hz125),
        _ => None,
    }
}

/// Converts a domain [`PollingRate`] to its polling interval in milliseconds.
/// `Hz2000` needs the extended report-rate feature and is not representable here.
pub fn rate_to_interval_ms(rate: PollingRate) -> Option<u8> {
    match rate {
        PollingRate::Hz1000 => Some(1),
        PollingRate::Hz500 => Some(2),
        PollingRate::Hz250 => Some(4),
        PollingRate::Hz125 => Some(8),
        PollingRate::Hz2000 => None,
    }
}

/// Handler namespace for feature 0x8060.
pub struct ReportRate;

impl ReportRate {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getReportRateList()` – supported polling intervals in milliseconds.
    pub fn supported_intervals_ms<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<Vec<u8>, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_REPORT_RATE_LIST, &[])?;
        let mask = *reply.params().first().ok_or_else(|| {
            HidppError::InvalidData("ReportRate.getReportRateList reply is empty".into())
        })?;
        Ok((0..8u8)
            .filter(|bit| mask & (1 << bit) != 0)
            .map(|bit| bit + 1)
            .collect())
    }

    /// `getReportRateList()` mapped to the domain polling rates it supports.
    pub fn supported_rates<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<Vec<PollingRate>, HidppError> {
        Ok(Self::supported_intervals_ms(client)?
            .into_iter()
            .filter_map(interval_ms_to_rate)
            .collect())
    }

    /// `getReportRate()` – current polling interval in milliseconds.
    pub fn interval_ms<T: Transport>(client: &mut HidppClient<T>) -> Result<u8, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_REPORT_RATE, &[])?;
        reply.params().first().copied().ok_or_else(|| {
            HidppError::InvalidData("ReportRate.getReportRate reply is empty".into())
        })
    }

    /// `getReportRate()` mapped to a [`PollingRate`].
    pub fn rate<T: Transport>(client: &mut HidppClient<T>) -> Result<PollingRate, HidppError> {
        let interval = Self::interval_ms(client)?;
        interval_ms_to_rate(interval).ok_or_else(|| {
            HidppError::InvalidData(format!(
                "device reported unsupported polling interval {interval} ms"
            ))
        })
    }

    /// `setReportRate(intervalMs)`.
    pub fn set_rate<T: Transport>(
        client: &mut HidppClient<T>,
        rate: PollingRate,
    ) -> Result<(), HidppError> {
        let interval = rate_to_interval_ms(rate).ok_or_else(|| {
            HidppError::InvalidData(format!(
                "polling rate {} Hz is not supported by feature 0x8060",
                rate.as_hz()
            ))
        })?;
        client.request_feature(FEATURE_ID, FN_SET_REPORT_RATE, &[interval])?;
        Ok(())
    }
}

/// Handler namespace for feature 0x8061 – ExtendedAdjustableReportRate.
///
/// This feature can represent 2000 Hz (500 µs). Its supported-rate mask is
/// carried in reply byte 1; byte 0 is not part of the mask.
pub struct ExtendedReportRate;

impl ExtendedReportRate {
    pub const FEATURE_ID: u16 = EXTENDED_FEATURE_ID;

    /// `getActualReportRateList()` – the one-byte supported-rate mask.
    pub fn supported_mask<T: Transport>(client: &mut HidppClient<T>) -> Result<u8, HidppError> {
        let reply =
            client.request_feature(EXTENDED_FEATURE_ID, FN_GET_ACTUAL_REPORT_RATE_LIST, &[])?;
        let params = reply.params();
        require_params(params, 2, "ExtendedReportRate.getActualReportRateList")?;
        Ok(params[1])
    }

    /// `getActualReportRateList()` mapped to modeled polling rates.
    pub fn supported_rates<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<Vec<PollingRate>, HidppError> {
        let mask = Self::supported_mask(client)?;
        Ok((0..=6u8)
            .filter(|bit| mask & (1 << bit) != 0)
            .filter_map(extended_code_to_rate)
            .collect())
    }

    /// `getReportRate(connection)` mapped to a [`PollingRate`].
    pub fn rate<T: Transport>(
        client: &mut HidppClient<T>,
        connection: ConnectionType,
    ) -> Result<PollingRate, HidppError> {
        let reply = client.request_feature(
            EXTENDED_FEATURE_ID,
            FN_GET_ACTUAL_REPORT_RATE,
            &[connection.code()],
        )?;
        let params = reply.params();
        require_params(params, 1, "ExtendedReportRate.getReportRate")?;
        extended_code_to_rate(params[0]).ok_or_else(|| {
            HidppError::InvalidData(format!(
                "device reported unsupported extended report-rate code {}",
                params[0]
            ))
        })
    }

    /// `setReportRate(connection, rate)`, rejected unless the current mask
    /// advertises the requested rate.
    pub fn set_rate<T: Transport>(
        client: &mut HidppClient<T>,
        _connection: ConnectionType,
        rate: PollingRate,
    ) -> Result<(), HidppError> {
        let code = extended_rate_to_code(rate);
        let mask = Self::supported_mask(client)?;
        if mask & (1 << code) == 0 {
            return Err(HidppError::InvalidData(format!(
                "polling rate {} Hz is not advertised by feature 0x8061",
                rate.as_hz()
            )));
        }
        client.request_feature(EXTENDED_FEATURE_ID, FN_SET_ACTUAL_REPORT_RATE, &[code])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::HidppClient;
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
    fn connection_type_maps_receiver_slots_to_wireless_and_direct_to_wired() {
        assert_eq!(
            ConnectionType::from_device_index(0xFF),
            ConnectionType::Wired
        );
        for slot in 1..=6u8 {
            assert_eq!(
                ConnectionType::from_device_index(slot),
                ConnectionType::GamingWireless,
                "receiver slot {slot} is a wireless link"
            );
        }
    }

    #[test]
    fn conversion_tables() {
        assert_eq!(interval_ms_to_rate(1), Some(PollingRate::Hz1000));
        assert_eq!(interval_ms_to_rate(2), Some(PollingRate::Hz500));
        assert_eq!(interval_ms_to_rate(4), Some(PollingRate::Hz250));
        assert_eq!(interval_ms_to_rate(8), Some(PollingRate::Hz125));
        assert_eq!(interval_ms_to_rate(3), None);
        assert_eq!(rate_to_interval_ms(PollingRate::Hz500), Some(2));
        assert_eq!(rate_to_interval_ms(PollingRate::Hz2000), None);
    }

    #[test]
    fn decodes_supported_rates_from_bitmask() {
        // bits 0, 1 and 3 set -> 1 ms, 2 ms, 4 ms
        let mut client = client(|req| {
            assert_eq!(req.function_id(), 0);
            req.reply(&[0b0000_1011])
        });
        let intervals = ReportRate::supported_intervals_ms(&mut client).unwrap();
        assert_eq!(intervals, vec![1, 2, 4]);
        assert_eq!(
            ReportRate::supported_rates(&mut client).unwrap(),
            vec![PollingRate::Hz1000, PollingRate::Hz500, PollingRate::Hz250]
        );
    }

    #[test]
    fn reads_and_writes_current_rate() {
        let mut client = client(|req| match req.function_id() {
            1 => req.reply(&[1]),
            2 => req.reply(&[]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        assert_eq!(ReportRate::rate(&mut client).unwrap(), PollingRate::Hz1000);

        ReportRate::set_rate(&mut client, PollingRate::Hz250).unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(request.function_id(), 2);
        assert_eq!(request.params()[0], 4);
    }

    #[test]
    fn rejects_unsupported_2000_hz_before_sending() {
        let mut client = client(|req| req.reply(&[]));
        assert!(matches!(
            ReportRate::set_rate(&mut client, PollingRate::Hz2000),
            Err(HidppError::InvalidData(_))
        ));
        assert!(client.transport().written().is_empty());
    }

    fn extended_client<F>(handler: F) -> HidppClient<MockTransport>
    where
        F: FnMut(&Report) -> Result<Report, HidppError> + Send + 'static,
    {
        let mut client = HidppClient::new(MockTransport::new(handler), DEVICE_INDEX_DIRECT);
        client.features_mut().insert(EXTENDED_FEATURE_ID, 8);
        client
    }

    #[test]
    fn extended_rate_codes_include_2000_hz() {
        assert_eq!(extended_rate_to_code(PollingRate::Hz125), 0);
        assert_eq!(extended_rate_to_code(PollingRate::Hz1000), 3);
        assert_eq!(extended_rate_to_code(PollingRate::Hz2000), 4);
        assert_eq!(extended_code_to_rate(0), Some(PollingRate::Hz125));
        assert_eq!(extended_code_to_rate(4), Some(PollingRate::Hz2000));
        assert_eq!(extended_code_to_rate(5), None);
    }

    #[test]
    fn extended_mask_uses_byte_one_and_ignores_byte_zero() {
        let mut client = extended_client(|req| {
            assert_eq!(req.function_id(), 1);
            req.reply(&[0xFF, 0b0001_0000])
        });
        assert_eq!(
            ExtendedReportRate::supported_rates(&mut client).unwrap(),
            vec![PollingRate::Hz2000]
        );
    }

    #[test]
    fn extended_decodes_2000_hz_and_queries_connection() {
        let mut client = HidppClient::new(
            MockTransport::new(|req| {
                assert_eq!(req.function_id(), 2);
                assert_eq!(req.params()[0], ConnectionType::GamingWireless.code());
                req.reply(&[4])
            }),
            2,
        );
        client.features_mut().insert(EXTENDED_FEATURE_ID, 8);
        assert_eq!(
            ExtendedReportRate::rate(&mut client, ConnectionType::GamingWireless).unwrap(),
            PollingRate::Hz2000
        );
    }

    #[test]
    fn extended_sets_2000_hz_only_when_mask_advertises_it() {
        let mut client = extended_client(|req| match req.function_id() {
            1 => req.reply(&[0, 0b0001_0000]),
            3 => req.reply(&[]),
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        ExtendedReportRate::set_rate(&mut client, ConnectionType::Wired, PollingRate::Hz2000)
            .unwrap();
        let written = client.transport().written();
        assert_eq!(written.len(), 2);
        assert_eq!(written[0].function_id(), 1);
        assert_eq!(written[1].function_id(), 3);
        assert_eq!(written[1].params()[0], 4);
    }

    #[test]
    fn extended_rejects_2000_hz_when_mask_lacks_it() {
        let mut client = extended_client(|req| {
            assert_eq!(req.function_id(), 1);
            req.reply(&[0xFF, 0b0000_1000])
        });
        assert!(matches!(
            ExtendedReportRate::set_rate(&mut client, ConnectionType::Wired, PollingRate::Hz2000),
            Err(HidppError::InvalidData(_))
        ));
        let written = client.transport().written();
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].function_id(), 1);
    }

    #[test]
    fn extended_filters_unmodeled_high_rates() {
        let mut client = extended_client(|req| req.reply(&[0, 0b0111_1111]));
        assert_eq!(
            ExtendedReportRate::supported_rates(&mut client).unwrap(),
            vec![
                PollingRate::Hz125,
                PollingRate::Hz250,
                PollingRate::Hz500,
                PollingRate::Hz1000,
                PollingRate::Hz2000,
            ]
        );
    }
}

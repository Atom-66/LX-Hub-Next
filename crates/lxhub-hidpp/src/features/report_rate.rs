//! HID++ 2.0 feature 0x8060 – Adjustable Report Rate.
//!
//! Functions: 0 `getReportRateList()` → byte 0 is a bitmask where bit `n`
//! (0-based) marks an interval of `n + 1` milliseconds; 1 `getReportRate()` →
//! byte 0 = current polling interval in ms; 2 `setReportRate(intervalMs)`.
//! Known intervals: 1 ms = 1000 Hz, 2 ms = 500 Hz, 4 ms = 250 Hz, 8 ms = 125 Hz.

use lxhub_core::PollingRate;

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x8060;

const FN_GET_REPORT_RATE_LIST: u8 = 0;
const FN_GET_REPORT_RATE: u8 = 1;
const FN_SET_REPORT_RATE: u8 = 2;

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
}

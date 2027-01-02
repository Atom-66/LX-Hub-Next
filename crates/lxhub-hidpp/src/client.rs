//! HID++ client: request/reply matching, software-ID sequencing, feature
//! discovery, and the feature-index cache.

use std::collections::BTreeMap;

use crate::error::HidppError;
use crate::framing::{Report, ReportId};
use crate::matcher::{Reply, match_reply};
use crate::transport::Transport;

pub const FEATURE_ROOT: u16 = 0x0000;
pub const FEATURE_FEATURE_SET: u16 = 0x0001;

/// Maximum number of unrelated reports skipped while waiting for a reply.
const MAX_READ_ATTEMPTS: usize = 16;
const SOFTWARE_ID_MAX: u8 = 15;
/// Short retry backoff for a transient timeout or busy reply (3 attempts).
const REQUEST_RETRY_BACKOFF_MS: [u64; 2] = [50, 150];

fn is_transient(err: &HidppError) -> bool {
    matches!(err, HidppError::Timeout | HidppError::Busy)
}

fn sleep_retry<T: Transport>(transport: &T, delay_ms: u64) -> Result<(), HidppError> {
    let mut remaining = delay_ms;
    while remaining > 0 {
        if transport.is_cancelled() {
            return Err(HidppError::Cancelled);
        }
        let chunk = remaining.min(10);
        std::thread::sleep(std::time::Duration::from_millis(chunk));
        remaining -= chunk;
    }
    if transport.is_cancelled() {
        return Err(HidppError::Cancelled);
    }
    Ok(())
}

/// Maps HID++ feature IDs (`0x0000`, `0x2201`, ...) to their feature index and
/// (when the root feature reports it) feature version.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeatureTable {
    entries: BTreeMap<u16, u8>,
    versions: BTreeMap<u16, u8>,
}

impl FeatureTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, feature_id: u16, index: u8) {
        self.entries.insert(feature_id, index);
    }

    /// Records a feature index together with the version the device reported.
    pub fn insert_version(&mut self, feature_id: u16, index: u8, version: u8) {
        self.entries.insert(feature_id, index);
        self.versions.insert(feature_id, version);
    }

    /// Feature version reported by IRoot.getFeature (0 when unavailable).
    pub fn version(&self, feature_id: u16) -> u8 {
        self.versions.get(&feature_id).copied().unwrap_or(0)
    }

    pub fn set_version(&mut self, feature_id: u16, version: u8) {
        self.versions.insert(feature_id, version);
    }

    pub fn index(&self, feature_id: u16) -> Option<u8> {
        self.entries.get(&feature_id).copied()
    }

    pub fn contains(&self, feature_id: u16) -> bool {
        self.entries.contains_key(&feature_id)
    }

    pub fn iter(&self) -> impl Iterator<Item = (u16, u8)> + '_ {
        self.entries.iter().map(|(&id, &idx)| (id, idx))
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// Sends HID++ requests over a [`Transport`] and matches the replies.
///
/// Feature requests are sent as long reports (as the Linux kernel driver does)
/// and both short and long replies are accepted. The software ID cycles through
/// `1..=15`; `0` is reserved for device notifications.
pub struct HidppClient<T: Transport> {
    transport: T,
    device_index: u8,
    next_software_id: u8,
    features: FeatureTable,
}

impl<T: Transport> HidppClient<T> {
    pub fn new(transport: T, device_index: u8) -> Self {
        Self {
            transport,
            device_index,
            next_software_id: 1,
            features: FeatureTable::new(),
        }
    }

    pub fn device_index(&self) -> u8 {
        self.device_index
    }

    pub fn set_device_index(&mut self, device_index: u8) {
        self.device_index = device_index;
    }

    pub fn features(&self) -> &FeatureTable {
        &self.features
    }

    pub fn features_mut(&mut self) -> &mut FeatureTable {
        &mut self.features
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn transport_mut(&mut self) -> &mut T {
        &mut self.transport
    }

    fn next_software_id(&mut self) -> u8 {
        let software_id = self.next_software_id;
        self.next_software_id = if software_id >= SOFTWARE_ID_MAX {
            1
        } else {
            software_id + 1
        };
        software_id
    }

    /// Sends a long request to a known feature index and waits for its matching reply.
    ///
    /// Transient timeouts and `EBUSY` replies are retried twice with a short
    /// 50/150 ms backoff (new software ID each attempt so stale replies are
    /// ignored). A device-switch cancellation aborts immediately with
    /// [`HidppError::Cancelled`].
    pub fn request(
        &mut self,
        feature_index: u8,
        function_id: u8,
        params: &[u8],
    ) -> Result<Report, HidppError> {
        self.request_with_id(ReportId::Long, feature_index, function_id, params)
    }

    /// Sends a short (`0x10`) request.
    ///
    /// HID++ 2.0 features on some firmware answer only to the report size the
    /// function expects: DPI and onboard-profile accessors take three parameter
    /// bytes and fit a short report, while their writes that carry a 16-byte
    /// payload need a long report.
    pub fn request_short(
        &mut self,
        feature_index: u8,
        function_id: u8,
        params: &[u8],
    ) -> Result<Report, HidppError> {
        self.request_with_id(ReportId::Short, feature_index, function_id, params)
    }

    /// Sends a long (`0x11`) request.
    pub fn request_long(
        &mut self,
        feature_index: u8,
        function_id: u8,
        params: &[u8],
    ) -> Result<Report, HidppError> {
        self.request_with_id(ReportId::Long, feature_index, function_id, params)
    }

    /// Writes a raw report directly through the transport (no HID++ 2.0 header
    /// wrapping, no reply waiting). Used by legacy raw-report features.
    pub fn write_raw(&mut self, bytes: &[u8]) -> Result<(), HidppError> {
        if self.transport.is_cancelled() {
            return Err(HidppError::Cancelled);
        }
        crate::diag::wire_frame(
            "TX",
            bytes,
            &format!("raw report bytes={}", bytes.len()),
        );
        self.transport.write_raw(bytes)
    }

    /// Sends a request with an explicit report size and waits for its reply,
    /// forwarding every unmatched incoming report to `observer` (used to
    /// collect asynchronous feature errors addressed to raw report streams).
    pub fn request_with_id_observer(
        &mut self,
        report_id: ReportId,
        feature_index: u8,
        function_id: u8,
        params: &[u8],
        observer: &mut dyn FnMut(&Report),
    ) -> Result<Report, HidppError> {
        for attempt in 0..=REQUEST_RETRY_BACKOFF_MS.len() {
            if self.transport.is_cancelled() {
                return Err(HidppError::Cancelled);
            }
            let software_id = self.next_software_id();
            let request = Report::new(
                report_id,
                self.device_index,
                feature_index,
                function_id,
                software_id,
                params,
            )?;
            let routing = request.as_request();
            crate::diag::wire_frame(
                "TX",
                &request.to_bytes(),
                &format!(
                    "feature_index={} function={} software_id={} bytes={}",
                    request.feature_index,
                    request.function_id(),
                    request.software_id(),
                    request.id.wire_len()
                ),
            );
            if let Err(err) = self.transport.write(&request) {
                if is_transient(&err)
                    && let Some(&delay_ms) = REQUEST_RETRY_BACKOFF_MS.get(attempt)
                {
                    sleep_retry(&self.transport, delay_ms)?;
                    continue;
                }
                return Err(err);
            }

            let mut last_err = None;
            for _ in 0..MAX_READ_ATTEMPTS {
                if self.transport.is_cancelled() {
                    return Err(HidppError::Cancelled);
                }
                match self.transport.read() {
                    Ok(report) => {
                        crate::diag::wire_frame(
                            "RX",
                            &report.to_bytes(),
                            &format!(
                                "feature_index={} function={} software_id={} bytes={}",
                                report.feature_index,
                                report.function_id(),
                                report.software_id(),
                                report.id.wire_len()
                            ),
                        );
                        observer(&report);
                        match match_reply(&routing, &report) {
                            Reply::Response(reply) => return Ok(reply),
                            Reply::Error(err) => {
                                return Err(HidppError::FeatureError {
                                    feature_index: err.feature_index,
                                    function_id: err.function_id(),
                                    code: err.code,
                                });
                            }
                            Reply::Ignore => continue,
                        }
                    }
                    Err(err) if is_transient(&err) => {
                        last_err = Some(err);
                        break;
                    }
                    Err(err) => return Err(err),
                }
            }
            let err = last_err.unwrap_or(HidppError::Timeout);
            if let Some(&delay_ms) = REQUEST_RETRY_BACKOFF_MS.get(attempt) {
                sleep_retry(&self.transport, delay_ms)?;
                continue;
            }
            return Err(match err {
                HidppError::Timeout => HidppError::RequestTimeout {
                    feature_index,
                    function_id,
                },
                other => other,
            });
        }
        Err(HidppError::RequestTimeout {
            feature_index,
            function_id,
        })
    }

    /// Sends a request with an explicit report size and waits for its reply.
    pub fn request_with_id(
        &mut self,
        report_id: ReportId,
        feature_index: u8,
        function_id: u8,
        params: &[u8],
    ) -> Result<Report, HidppError> {
        self.request_with_id_observer(report_id, feature_index, function_id, params, &mut |_| {})
    }

    /// Queries IRoot (feature index 0) for `feature_id` and caches the index
    /// and version. The reply layout is index, feature type, feature version.
    fn root_get_feature(&mut self, feature_id: u16) -> Result<u8, HidppError> {
        let reply = self.request(0, 0, &[(feature_id >> 8) as u8, feature_id as u8, 0x00])?;
        let params = reply.params();
        let index = *params
            .first()
            .ok_or_else(|| HidppError::InvalidData("IRoot.getFeature reply is empty".into()))?;
        if index == 0 {
            return Err(HidppError::UnsupportedFeature(feature_id));
        }
        let version = params.get(2).copied().unwrap_or(0);
        self.features.insert_version(feature_id, index, version);
        Ok(index)
    }

    /// Returns the feature index for `feature_id`, looking it up if needed.
    pub fn feature_index(&mut self, feature_id: u16) -> Result<u8, HidppError> {
        if feature_id == FEATURE_ROOT {
            return Ok(0);
        }
        if let Some(index) = self.features.index(feature_id) {
            return Ok(index);
        }
        self.root_get_feature(feature_id)
    }

    /// Resolves `feature_id` and sends a long request to `function_id` on it.
    pub fn request_feature(
        &mut self,
        feature_id: u16,
        function_id: u8,
        params: &[u8],
    ) -> Result<Report, HidppError> {
        self.request_feature_with_id(ReportId::Long, feature_id, function_id, params)
    }

    /// Resolves `feature_id` and sends a short (`0x10`) request to `function_id`.
    pub fn request_feature_short(
        &mut self,
        feature_id: u16,
        function_id: u8,
        params: &[u8],
    ) -> Result<Report, HidppError> {
        self.request_feature_with_id(ReportId::Short, feature_id, function_id, params)
    }

    /// Resolves `feature_id` and sends a long (`0x11`) request.
    pub fn request_feature_long(
        &mut self,
        feature_id: u16,
        function_id: u8,
        params: &[u8],
    ) -> Result<Report, HidppError> {
        self.request_feature_with_id(ReportId::Long, feature_id, function_id, params)
    }

    /// Resolves `feature_id` and sends a request with an explicit report size.
    pub fn request_feature_with_id(
        &mut self,
        report_id: ReportId,
        feature_id: u16,
        function_id: u8,
        params: &[u8],
    ) -> Result<Report, HidppError> {
        let index = self.feature_index(feature_id)?;
        self.request_with_id(report_id, index, function_id, params)
    }

    /// Walks IRoot and IFeatureSet and replaces the cached feature table.
    pub fn discover_features(&mut self) -> Result<FeatureTable, HidppError> {
        let mut table = FeatureTable::new();
        table.insert(FEATURE_ROOT, 0);
        self.features = table;

        let feature_set_index = self.root_get_feature(FEATURE_FEATURE_SET)?;
        let count_reply = self.request(feature_set_index, 0, &[0, 0, 0])?;
        let count = *count_reply
            .params()
            .first()
            .ok_or_else(|| HidppError::InvalidData("IFeatureSet.getCount reply is empty".into()))?;

        for position in 1..=count {
            let reply = self.request(feature_set_index, 1, &[position, 0, 0])?;
            let params = reply.params();
            if params.len() < 2 {
                return Err(HidppError::InvalidData(format!(
                    "IFeatureSet.getFeatureID({position}) reply is too short"
                )));
            }
            let feature_id = u16::from_be_bytes([params[0], params[1]]);
            if feature_id != FEATURE_ROOT && feature_id != u16::MAX {
                self.features.insert(feature_id, position);
                if let Some(version) = params.get(3) {
                    self.features.set_version(feature_id, *version);
                }
            }
        }

        Ok(self.features.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cancel::CancelSignal;
    use crate::framing::ReportId;
    use crate::transport::MockTransport;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };
    use std::time::{Duration, Instant};

    #[test]
    fn retries_transient_timeout_then_succeeds() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let counter = attempts.clone();
        let transport = MockTransport::new(move |req: &Report| {
            if counter.fetch_add(1, Ordering::SeqCst) == 0 {
                Err(HidppError::Timeout)
            } else {
                req.reply(&[0x42])
            }
        });
        let mut client = HidppClient::new(transport, 0xFF);
        let started = Instant::now();
        let reply = client.request(3, 1, &[]).expect("retry succeeds");
        let elapsed = started.elapsed();

        assert_eq!(reply.params()[0], 0x42);
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        assert_eq!(client.transport().written().len(), 2);
        assert!(elapsed >= Duration::from_millis(40), "{elapsed:?}");
        assert!(elapsed < Duration::from_millis(400), "{elapsed:?}");
    }

    #[test]
    fn retries_transient_busy_then_succeeds() {
        let attempts = Arc::new(AtomicUsize::new(0));
        let counter = attempts.clone();
        let transport = MockTransport::new(move |req: &Report| {
            if counter.fetch_add(1, Ordering::SeqCst) < 2 {
                Err(HidppError::Busy)
            } else {
                req.reply(&[0x24])
            }
        });
        let mut client = HidppClient::new(transport, 0xFF);
        let reply = client.request(4, 2, &[]).expect("retry succeeds");
        assert_eq!(reply.params()[0], 0x24);
        assert_eq!(attempts.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn gives_up_after_short_retries_with_operation_details() {
        let transport = MockTransport::new(|_req: &Report| Err(HidppError::Timeout));
        let mut client = HidppClient::new(transport, 0xFF);
        let started = Instant::now();
        let err = client.request(5, 7, &[]).unwrap_err();
        let elapsed = started.elapsed();
        assert!(
            matches!(
                err,
                HidppError::RequestTimeout {
                    feature_index: 5,
                    function_id: 7
                }
            ),
            "{err:?}"
        );
        assert_eq!(client.transport().written().len(), 3);
        assert!(elapsed >= Duration::from_millis(150), "{elapsed:?}");
        assert!(elapsed < Duration::from_millis(700), "{elapsed:?}");
        assert!(err.to_string().contains("feature index 5"));
        assert!(err.to_string().contains("function 7"));
    }

    #[test]
    fn cancellation_aborts_in_flight_retry_immediately() {
        let signal = CancelSignal::new();
        let canceller = signal.clone();
        let transport = MockTransport::new(move |_req: &Report| {
            canceller.advance();
            Err(HidppError::Timeout)
        })
        .with_cancel(signal.token());
        let mut client = HidppClient::new(transport, 0xFF);
        let started = Instant::now();
        let err = client.request(2, 0, &[]).unwrap_err();
        let elapsed = started.elapsed();
        assert!(matches!(err, HidppError::Cancelled), "{err:?}");
        assert_eq!(client.transport().written().len(), 1);
        assert!(elapsed < Duration::from_millis(50), "{elapsed:?}");
    }

    #[test]
    fn matching_reply_still_resolves_without_retry() {
        let transport = MockTransport::new(|req: &Report| req.reply(&[0x01]));
        let mut client = HidppClient::new(transport, 0xFF);
        let reply = client.request(1, 0, &[0x00]).unwrap();
        assert_eq!(reply.params()[0], 0x01);
        assert_eq!(client.transport().written().len(), 1);
        let _ = ReportId::Long;
    }
}

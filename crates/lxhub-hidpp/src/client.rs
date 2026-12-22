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

/// Maps HID++ feature IDs (`0x0000`, `0x2201`, ...) to their feature index.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FeatureTable {
    entries: BTreeMap<u16, u8>,
}

impl FeatureTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn insert(&mut self, feature_id: u16, index: u8) {
        self.entries.insert(feature_id, index);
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

    /// Sends a request to a known feature index and waits for its matching reply.
    pub fn request(
        &mut self,
        feature_index: u8,
        function_id: u8,
        params: &[u8],
    ) -> Result<Report, HidppError> {
        let software_id = self.next_software_id();
        let request = Report::new(
            ReportId::Long,
            self.device_index,
            feature_index,
            function_id,
            software_id,
            params,
        )?;
        let routing = request.as_request();
        self.transport.write(&request)?;
        for _ in 0..MAX_READ_ATTEMPTS {
            let report = self.transport.read()?;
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
        Err(HidppError::Timeout)
    }

    /// Queries IRoot (feature index 0) for `feature_id` and caches the result.
    fn root_get_feature(&mut self, feature_id: u16) -> Result<u8, HidppError> {
        let reply = self.request(0, 0, &[(feature_id >> 8) as u8, feature_id as u8])?;
        let index = *reply
            .params()
            .first()
            .ok_or_else(|| HidppError::InvalidData("IRoot.getFeature reply is empty".into()))?;
        if index == 0 {
            return Err(HidppError::UnsupportedFeature(feature_id));
        }
        self.features.insert(feature_id, index);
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

    /// Resolves `feature_id` and sends a request to `function_id` on it.
    pub fn request_feature(
        &mut self,
        feature_id: u16,
        function_id: u8,
        params: &[u8],
    ) -> Result<Report, HidppError> {
        let index = self.feature_index(feature_id)?;
        self.request(index, function_id, params)
    }

    /// Walks IRoot and IFeatureSet and replaces the cached feature table.
    pub fn discover_features(&mut self) -> Result<FeatureTable, HidppError> {
        let mut table = FeatureTable::new();
        table.insert(FEATURE_ROOT, 0);
        self.features = table;

        let feature_set_index = self.root_get_feature(FEATURE_FEATURE_SET)?;
        let count_reply = self.request(feature_set_index, 0, &[])?;
        let count = *count_reply
            .params()
            .first()
            .ok_or_else(|| HidppError::InvalidData("IFeatureSet.getCount reply is empty".into()))?;

        for position in 1..=count {
            let reply = self.request(feature_set_index, 1, &[position])?;
            let params = reply.params();
            if params.len() < 2 {
                return Err(HidppError::InvalidData(format!(
                    "IFeatureSet.getFeatureID({position}) reply is too short"
                )));
            }
            let feature_id = u16::from_be_bytes([params[0], params[1]]);
            if feature_id != FEATURE_ROOT && feature_id != u16::MAX {
                self.features.insert(feature_id, position);
            }
        }

        Ok(self.features.clone())
    }
}

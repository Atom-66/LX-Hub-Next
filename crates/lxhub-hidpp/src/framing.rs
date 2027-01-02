//! HID++ 2.0 report framing: 7-byte short (`0x10`) and 20-byte long (`0x11`) reports.
//!
//! Wire layout:
//! - byte 0: report ID (`0x10` short, `0x11` long)
//! - byte 1: device index (`0xFF` for a directly connected device)
//! - byte 2: feature index (`0xFF` marks an error report)
//! - byte 3: `(function_id << 4) | software_id`; `software_id == 0` marks a notification
//! - bytes 4..: 3 parameter bytes (short) or 16 parameter bytes (long)
//!
//! Error reports do not use a bit in byte 3. Instead byte 2 is `0xFF`, byte 3 holds
//! the original feature index, byte 4 the original `(function_id << 4) | software_id`
//! byte, and byte 5 the HID++ error code.

use crate::error::HidppError;
use crate::matcher::{ErrorInfo, Request};

pub const SHORT_REPORT_ID: u8 = 0x10;
pub const LONG_REPORT_ID: u8 = 0x11;
pub const SHORT_REPORT_LEN: usize = 7;
pub const LONG_REPORT_LEN: usize = 20;
pub const SHORT_PARAM_LEN: usize = 3;
pub const LONG_PARAM_LEN: usize = 16;
/// Device index used for a device connected directly over USB (or a wired mouse).
pub const DEVICE_INDEX_DIRECT: u8 = 0xFF;
/// Feature index value that marks an error report.
pub const ERROR_FEATURE_INDEX: u8 = 0xFF;
/// Software ID reserved for device-initiated notifications.
pub const NOTIFICATION_SOFTWARE_ID: u8 = 0;

/// Packs a 4-bit function ID and a 4-bit software ID into byte 3.
pub const fn function_byte(function_id: u8, software_id: u8) -> u8 {
    ((function_id & 0x0F) << 4) | (software_id & 0x0F)
}

/// Splits byte 3 into `(function_id, software_id)`.
pub const fn split_function_byte(byte: u8) -> (u8, u8) {
    (byte >> 4, byte & 0x0F)
}

/// The two HID++ report sizes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReportId {
    Short,
    Long,
}

impl ReportId {
    pub const fn wire(self) -> u8 {
        match self {
            ReportId::Short => SHORT_REPORT_ID,
            ReportId::Long => LONG_REPORT_ID,
        }
    }

    pub const fn from_wire(id: u8) -> Option<Self> {
        match id {
            SHORT_REPORT_ID => Some(ReportId::Short),
            LONG_REPORT_ID => Some(ReportId::Long),
            _ => None,
        }
    }

    /// Total wire length including the report ID.
    pub const fn wire_len(self) -> usize {
        match self {
            ReportId::Short => SHORT_REPORT_LEN,
            ReportId::Long => LONG_REPORT_LEN,
        }
    }

    /// Number of parameter bytes after the 4-byte header.
    pub const fn param_len(self) -> usize {
        match self {
            ReportId::Short => SHORT_PARAM_LEN,
            ReportId::Long => LONG_PARAM_LEN,
        }
    }
}

/// A decoded HID++ report. `params` is always 16 bytes of storage; use
/// [`Report::params`] to obtain the active slice for the report size.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    pub id: ReportId,
    pub device_index: u8,
    pub feature_index: u8,
    pub function_byte: u8,
    pub params: [u8; LONG_PARAM_LEN],
}

impl Report {
    /// Builds a report of the given size, validating the parameter length.
    pub fn new(
        id: ReportId,
        device_index: u8,
        feature_index: u8,
        function_id: u8,
        software_id: u8,
        params: &[u8],
    ) -> Result<Self, HidppError> {
        if params.len() > id.param_len() {
            return Err(HidppError::Frame(format!(
                "{} parameter bytes do not fit a {:?} report",
                params.len(),
                id
            )));
        }
        let mut storage = [0u8; LONG_PARAM_LEN];
        storage[..params.len()].copy_from_slice(params);
        Ok(Self {
            id,
            device_index,
            feature_index,
            function_byte: function_byte(function_id, software_id),
            params: storage,
        })
    }

    /// Builds the smallest report that fits `params`.
    pub fn new_auto(
        device_index: u8,
        feature_index: u8,
        function_id: u8,
        software_id: u8,
        params: &[u8],
    ) -> Result<Self, HidppError> {
        let id = if params.len() <= SHORT_PARAM_LEN {
            ReportId::Short
        } else {
            ReportId::Long
        };
        Self::new(
            id,
            device_index,
            feature_index,
            function_id,
            software_id,
            params,
        )
    }

    /// Active parameter bytes for this report's size.
    pub fn params(&self) -> &[u8] {
        &self.params[..self.id.param_len()]
    }

    pub fn function_id(&self) -> u8 {
        split_function_byte(self.function_byte).0
    }

    pub fn software_id(&self) -> u8 {
        split_function_byte(self.function_byte).1
    }

    /// `true` for device-initiated notifications (`software_id == 0`).
    pub fn is_notification(&self) -> bool {
        self.software_id() == NOTIFICATION_SOFTWARE_ID
    }

    /// `true` when byte 2 is the `0xFF` error marker.
    pub fn is_error(&self) -> bool {
        self.feature_index == ERROR_FEATURE_INDEX
    }

    /// Decodes the payload of an error report, if this is one.
    pub fn error_info(&self) -> Option<ErrorInfo> {
        if !self.is_error() {
            return None;
        }
        let params = self.params();
        if params.len() < 2 {
            return None;
        }
        Some(ErrorInfo {
            feature_index: self.function_byte,
            function_byte: params[0],
            code: params[1],
        })
    }

    /// Routing information needed to match a reply to this request.
    pub fn as_request(&self) -> Request {
        Request {
            device_index: self.device_index,
            feature_index: self.feature_index,
            function_byte: self.function_byte,
        }
    }

    /// Encodes the report to its wire bytes, starting with the report ID.
    pub fn to_bytes(&self) -> Vec<u8> {
        let len = self.id.wire_len();
        let param_len = self.id.param_len();
        let mut out = Vec::with_capacity(len);
        out.push(self.id.wire());
        out.push(self.device_index);
        out.push(self.feature_index);
        out.push(self.function_byte);
        out.extend_from_slice(&self.params[..param_len]);
        out
    }

    /// Decodes wire bytes as read from a hidraw device.
    pub fn decode(bytes: &[u8]) -> Result<Self, HidppError> {
        let Some(&wire) = bytes.first() else {
            return Err(HidppError::Frame("empty report".into()));
        };
        let id = ReportId::from_wire(wire)
            .ok_or_else(|| HidppError::Frame(format!("unknown report ID 0x{wire:02x}")))?;
        if bytes.len() < id.wire_len() {
            return Err(HidppError::Frame(format!(
                "{:?} report truncated: {} of {} bytes",
                id,
                bytes.len(),
                id.wire_len()
            )));
        }
        let mut params = [0u8; LONG_PARAM_LEN];
        let param_len = id.param_len();
        params[..param_len].copy_from_slice(&bytes[4..4 + param_len]);
        Ok(Self {
            id,
            device_index: bytes[1],
            feature_index: bytes[2],
            function_byte: bytes[3],
            params,
        })
    }

    /// Builds the reply that echoes this request's device index, feature index,
    /// and function/software byte.
    pub fn reply(&self, params: &[u8]) -> Result<Self, HidppError> {
        Self::new_auto(
            self.device_index,
            self.feature_index,
            self.function_id(),
            self.software_id(),
            params,
        )
    }

    /// Builds a short (`0x10`) reply echoing this request's routing bytes.
    pub fn reply_short(&self, params: &[u8]) -> Result<Self, HidppError> {
        Self::new(
            ReportId::Short,
            self.device_index,
            self.feature_index,
            self.function_id(),
            self.software_id(),
            params,
        )
    }

    /// Builds a long (`0x11`) reply echoing this request's routing bytes.
    pub fn reply_long(&self, params: &[u8]) -> Result<Self, HidppError> {
        Self::new(
            ReportId::Long,
            self.device_index,
            self.feature_index,
            self.function_id(),
            self.software_id(),
            params,
        )
    }

    /// Builds the HID++ error reply for this request.
    pub fn error_reply(&self, code: u8) -> Self {
        let mut params = [0u8; LONG_PARAM_LEN];
        params[0] = self.function_byte;
        params[1] = code;
        Self {
            id: ReportId::Short,
            device_index: self.device_index,
            feature_index: ERROR_FEATURE_INDEX,
            // Byte 3 of an error report carries the original feature index.
            function_byte: self.feature_index,
            params,
        }
    }
}

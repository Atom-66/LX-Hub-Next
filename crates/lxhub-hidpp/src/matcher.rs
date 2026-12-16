//! Matching incoming HID++ reports against an outstanding request.

use crate::framing::{Report, split_function_byte};

/// Routing fields copied from a request to match incoming reports against it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Request {
    pub device_index: u8,
    pub feature_index: u8,
    pub function_byte: u8,
}

/// Decoded body of an error report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ErrorInfo {
    pub feature_index: u8,
    /// Original `(function_id << 4) | software_id` byte.
    pub function_byte: u8,
    pub code: u8,
}

impl ErrorInfo {
    pub fn function_id(&self) -> u8 {
        split_function_byte(self.function_byte).0
    }

    pub fn software_id(&self) -> u8 {
        split_function_byte(self.function_byte).1
    }
}

/// Result of matching an incoming report against an outstanding request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Response(Report),
    Error(ErrorInfo),
    /// Not a reply to this request (notification or unrelated traffic).
    Ignore,
}

/// Decides whether `report` answers `request`.
///
/// Normal replies must match the feature index and the full function/software
/// byte. Error replies match on the embedded original feature index and
/// function/software byte. Notifications never match a request.
pub fn match_reply(request: &Request, report: &Report) -> Reply {
    if report.device_index != request.device_index {
        return Reply::Ignore;
    }
    if report.is_error() {
        return match report.error_info() {
            Some(err)
                if err.feature_index == request.feature_index
                    && err.function_byte == request.function_byte =>
            {
                Reply::Error(err)
            }
            _ => Reply::Ignore,
        };
    }
    if report.is_notification() {
        return Reply::Ignore;
    }
    if report.feature_index == request.feature_index
        && report.function_byte == request.function_byte
    {
        Reply::Response(report.clone())
    } else {
        Reply::Ignore
    }
}

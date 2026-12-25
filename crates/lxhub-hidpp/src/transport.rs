//! Transport abstraction plus an in-memory mock transport for unit tests.

use std::collections::VecDeque;

use crate::error::HidppError;
use crate::framing::Report;

/// A bidirectional report channel (Linux hidraw in production, mock in tests).
pub trait Transport: Send {
    fn write(&mut self, report: &Report) -> Result<(), HidppError>;
    fn read(&mut self) -> Result<Report, HidppError>;

    /// `true` when the owning device generation was superseded by a newer
    /// selection and blocking operations should abort promptly.
    fn is_cancelled(&self) -> bool {
        false
    }
}

/// Scripted transport: every written report is handed to `handler`, whose reply
/// is returned by the next [`Transport::read`] call.
pub struct MockTransport {
    handler: MockHandler,
    written: Vec<Report>,
    pending: VecDeque<Result<Report, HidppError>>,
    cancel: Option<crate::cancel::CancelToken>,
}

type MockHandler = Box<dyn FnMut(&Report) -> Result<Report, HidppError> + Send>;

impl MockTransport {
    /// Creates a mock whose replies are produced by `handler` for each request.
    pub fn new<F>(handler: F) -> Self
    where
        F: FnMut(&Report) -> Result<Report, HidppError> + Send + 'static,
    {
        Self {
            handler: Box::new(handler),
            written: Vec::new(),
            pending: VecDeque::new(),
            cancel: None,
        }
    }

    /// Binds a cancellation token so tests can observe prompt aborts.
    pub fn with_cancel(mut self, token: crate::cancel::CancelToken) -> Self {
        self.cancel = Some(token);
        self
    }

    /// Every request written through this transport, in order.
    pub fn written(&self) -> &[Report] {
        &self.written
    }

    /// The most recent request written through this transport.
    pub fn last_written(&self) -> Option<&Report> {
        self.written.last()
    }
}

impl Transport for MockTransport {
    fn write(&mut self, report: &Report) -> Result<(), HidppError> {
        self.written.push(report.clone());
        let reply = (self.handler)(report);
        self.pending.push_back(reply);
        Ok(())
    }

    fn read(&mut self) -> Result<Report, HidppError> {
        self.pending.pop_front().unwrap_or(Err(HidppError::Timeout))
    }

    fn is_cancelled(&self) -> bool {
        self.cancel
            .as_ref()
            .is_some_and(|token| token.is_cancelled())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framing::ReportId;

    #[test]
    fn mock_returns_handler_reply_and_records_requests() {
        let mut transport = MockTransport::new(|req| req.reply(&[0x42]));
        let request = Report::new(ReportId::Long, 0xFF, 3, 1, 5, &[0x00]).unwrap();
        transport.write(&request).unwrap();
        let response = transport.read().unwrap();
        assert_eq!(response.params()[0], 0x42);
        assert_eq!(response.function_byte, request.function_byte);
        assert_eq!(transport.written(), &[request]);
        assert!(matches!(transport.read(), Err(HidppError::Timeout)));
    }
}

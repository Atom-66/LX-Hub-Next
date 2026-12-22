//! Tests for report framing, error-report decoding, and reply matching.

use lxhub_hidpp::framing::{ERROR_FEATURE_INDEX, split_function_byte};
use lxhub_hidpp::{ErrorInfo, HidppError, Reply, Report, ReportId, function_byte, match_reply};

#[test]
fn function_byte_packs_nibbles() {
    assert_eq!(function_byte(3, 1), 0x31);
    assert_eq!(function_byte(15, 15), 0xFF);
    assert_eq!(function_byte(0x13, 0x11), 0x31);
    assert_eq!(split_function_byte(0x31), (3, 1));
    assert_eq!(split_function_byte(0xAB), (0x0A, 0x0B));
}

#[test]
fn short_and_long_reports_encode_to_expected_lengths() {
    let short = Report::new(ReportId::Short, 0xFF, 4, 2, 1, &[0xAA, 0xBB]).unwrap();
    let wire = short.to_bytes();
    assert_eq!(wire.len(), 7);
    assert_eq!(wire[0], 0x10);
    assert_eq!(wire[1], 0xFF);
    assert_eq!(wire[2], 4);
    assert_eq!(wire[3], 0x21);
    assert_eq!(&wire[4..], &[0xAA, 0xBB, 0x00]);

    let long = Report::new(ReportId::Long, 0xFF, 9, 1, 15, &[0u8; 16]).unwrap();
    assert_eq!(long.to_bytes().len(), 20);
    assert_eq!(long.to_bytes()[0], 0x11);
    assert_eq!(long.to_bytes()[3], 0x1F);
}

#[test]
fn decode_round_trips_wire_bytes() {
    let report = Report::new(ReportId::Long, 0xFF, 7, 2, 5, &[1, 2, 3, 4]).unwrap();
    assert_eq!(Report::decode(&report.to_bytes()).unwrap(), report);
}

#[test]
fn decode_rejects_bad_frames() {
    assert!(matches!(Report::decode(&[]), Err(HidppError::Frame(_))));
    assert!(matches!(
        Report::decode(&[0x12, 0, 0, 0, 0, 0, 0]),
        Err(HidppError::Frame(_))
    ));
    assert!(matches!(
        Report::decode(&[0x11, 0, 0, 0]),
        Err(HidppError::Frame(_))
    ));
}

#[test]
fn parameters_must_fit_report_size() {
    assert!(Report::new(ReportId::Short, 0xFF, 1, 0, 1, &[0; 4]).is_err());
    assert!(Report::new(ReportId::Long, 0xFF, 1, 0, 1, &[0; 17]).is_err());
}

#[test]
fn error_reply_uses_marker_and_embedded_routing() {
    let request = Report::new(ReportId::Long, 0xFF, 4, 2, 7, &[]).unwrap();
    let err = request.error_reply(0x05);
    assert_eq!(err.id, ReportId::Short);
    assert_eq!(err.feature_index, ERROR_FEATURE_INDEX);
    assert_eq!(err.function_byte, 4);
    assert_eq!(err.params()[0], request.function_byte);
    assert_eq!(err.params()[1], 0x05);
    assert!(err.is_error());

    let info = ErrorInfo {
        feature_index: 4,
        function_byte: request.function_byte,
        code: 5,
    };
    assert_eq!(err.error_info(), Some(info));
    assert_eq!(info.function_id(), 2);
    assert_eq!(info.software_id(), 7);
    assert_eq!(match_reply(&request.as_request(), &err), Reply::Error(info));
}

#[test]
fn matcher_ignores_notifications_and_mismatches() {
    let request = Report::new(ReportId::Long, 0xFF, 4, 2, 3, &[]).unwrap();
    let routing = request.as_request();

    let notification = Report::new(ReportId::Long, 0xFF, 4, 2, 0, &[1, 2]).unwrap();
    assert!(notification.is_notification());
    assert_eq!(match_reply(&routing, &notification), Reply::Ignore);

    let other_function = Report::new(ReportId::Long, 0xFF, 4, 3, 3, &[]).unwrap();
    assert_eq!(match_reply(&routing, &other_function), Reply::Ignore);

    let other_feature = Report::new(ReportId::Long, 0xFF, 5, 2, 3, &[]).unwrap();
    assert_eq!(match_reply(&routing, &other_feature), Reply::Ignore);

    let other_device = Report::new(ReportId::Long, 0x01, 4, 2, 3, &[]).unwrap();
    assert_eq!(match_reply(&routing, &other_device), Reply::Ignore);

    let response = request.reply(&[9, 8, 7]).unwrap();
    assert_eq!(match_reply(&routing, &response), Reply::Response(response));
}

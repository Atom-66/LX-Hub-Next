//! Integration tests for discovery, request/reply matching, and error paths
//! over mock transports.

use std::collections::VecDeque;

use lxhub_hidpp::framing::{Report, ReportId};
use lxhub_hidpp::{DEVICE_INDEX_DIRECT, HidppClient, HidppError, MockTransport, Transport};

/// Feature IDs returned by the mock IFeatureSet, at indices 1..=5.
const FEATURE_IDS: [u16; 5] = [0x0001, 0x0003, 0x0005, 0x2201, 0x8100];

fn discovery_handler(req: &Report) -> Result<Report, HidppError> {
    if req.feature_index == 0 && req.function_id() == 0 {
        let params = req.params();
        let feature_id = u16::from_be_bytes([params[0], params[1]]);
        let index = FEATURE_IDS
            .iter()
            .position(|&id| id == feature_id)
            .map(|pos| (pos + 1) as u8)
            .unwrap_or(0);
        return req.reply(&[index, 0x00, 0x00]);
    }
    if req.feature_index == 1 {
        return match req.function_id() {
            0 => req.reply(&[FEATURE_IDS.len() as u8]),
            1 => {
                let position = req.params()[0] as usize;
                let id = FEATURE_IDS[position - 1];
                req.reply(&id.to_be_bytes())
            }
            _ => Err(HidppError::InvalidData(
                "unexpected IFeatureSet function".into(),
            )),
        };
    }
    if req.feature_index == 4 {
        return req.reply(&[0]);
    }
    Err(HidppError::InvalidData(format!(
        "unexpected request {req:?}"
    )))
}

#[test]
fn discovery_walks_root_and_feature_set() {
    let mut client = HidppClient::new(MockTransport::new(discovery_handler), DEVICE_INDEX_DIRECT);
    let table = client.discover_features().unwrap();

    assert_eq!(table.index(0x0000), Some(0));
    assert_eq!(table.index(0x0001), Some(1));
    assert_eq!(table.index(0x0003), Some(2));
    assert_eq!(table.index(0x0005), Some(3));
    assert_eq!(table.index(0x2201), Some(4));
    assert_eq!(table.index(0x8100), Some(5));
    assert_eq!(table.len(), 6);

    // First request: IRoot.getFeature(0x0001), long report, software ID 1.
    let first = &client.transport().written()[0];
    assert_eq!(first.id, ReportId::Long);
    assert_eq!(first.feature_index, 0);
    assert_eq!(first.function_byte, 0x01);
    assert_eq!(&first.params()[..2], &[0x00, 0x01]);
}

#[test]
fn lazy_feature_lookup_and_unsupported_feature() {
    let mut client = HidppClient::new(MockTransport::new(discovery_handler), DEVICE_INDEX_DIRECT);
    // Not cached: triggers IRoot.getFeature(0x2201) -> index 4.
    let reply = client.request_feature(0x2201, 0, &[]).unwrap();
    assert_eq!(reply.feature_index, 4);

    // Unknown feature id returns index 0 -> UnsupportedFeature.
    assert!(matches!(
        client.feature_index(0x9999),
        Err(HidppError::UnsupportedFeature(0x9999))
    ));
}

#[test]
fn error_reply_is_mapped_to_feature_error() {
    let mut client = HidppClient::new(
        MockTransport::new(|req: &Report| Ok(req.error_reply(0x05))),
        DEVICE_INDEX_DIRECT,
    );
    client.features_mut().insert(0x2201, 4);

    match client.request_feature(0x2201, 2, &[0]) {
        Err(HidppError::FeatureError {
            feature_index,
            function_id,
            code,
        }) => {
            assert_eq!(feature_index, 4);
            assert_eq!(function_id, 2);
            assert_eq!(code, 0x05);
        }
        other => panic!("expected FeatureError, got {other:?}"),
    }
}

#[test]
fn software_ids_cycle_one_to_fifteen() {
    let mut client = HidppClient::new(
        MockTransport::new(|req: &Report| req.reply(&[])),
        DEVICE_INDEX_DIRECT,
    );
    client.features_mut().insert(0x0003, 2);
    for _ in 0..16 {
        client.request_feature(0x0003, 0, &[]).unwrap();
    }
    let ids: Vec<u8> = client
        .transport()
        .written()
        .iter()
        .map(Report::software_id)
        .collect();
    assert_eq!(&ids[..3], &[1, 2, 3]);
    assert_eq!(ids[14], 15);
    assert_eq!(ids[15], 1);
}

/// Custom transport that yields a notification before the real reply.
struct NotificationTransport {
    pending: VecDeque<Report>,
}

impl Transport for NotificationTransport {
    fn write(&mut self, report: &Report) -> Result<(), HidppError> {
        let notification = Report::new(
            ReportId::Long,
            report.device_index,
            report.feature_index,
            0,
            0,
            &[0xAA],
        )?;
        self.pending.push_back(notification);
        self.pending.push_back(report.reply(&[0x42])?);
        Ok(())
    }

    fn read(&mut self) -> Result<Report, HidppError> {
        self.pending.pop_front().ok_or(HidppError::Timeout)
    }
}

#[test]
fn notifications_are_skipped_while_waiting_for_reply() {
    let mut client = HidppClient::new(
        NotificationTransport {
            pending: VecDeque::new(),
        },
        DEVICE_INDEX_DIRECT,
    );
    client.features_mut().insert(0x0005, 3);
    let reply = client.request_feature(0x0005, 0, &[]).unwrap();
    assert_eq!(reply.params()[0], 0x42);
}

#[test]
fn device_facade_discovers_features() {
    use lxhub_hidpp::HidppDevice;

    let device =
        HidppDevice::open(MockTransport::new(discovery_handler), DEVICE_INDEX_DIRECT).unwrap();
    assert_eq!(device.features().len(), 6);
    assert!(device.has_feature(0x2201));
    assert!(device.has_feature(0x8100));
    assert!(!device.has_feature(0x8070));
}

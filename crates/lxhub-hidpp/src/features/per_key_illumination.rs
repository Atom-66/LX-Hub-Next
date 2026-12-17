//! HID++ 2.0 feature 0x8081 – PerKeyIllumination.
//!
//! Function 1 stages up to four individual zone colours as four `[id, r, g, b]`
//! slots; function 7 commits the staged frame. Zone IDs `0x00` and `0xFF` are
//! end-of-list sentinels and are rejected before any write.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x8081;

const FN_SET_INDIVIDUAL_RGB_ZONES: u8 = 0x01;
const FN_FRAME_END: u8 = 0x07;

const ZONE_ID_SENTINEL_START: u8 = 0x00;
const ZONE_ID_SENTINEL_END: u8 = 0xFF;

/// Handler namespace for feature 0x8081.
pub struct PerKeyIllumination;

impl PerKeyIllumination {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// Stages one individual zone colour and commits the frame in volatile
    /// memory.
    pub fn set_color<T: Transport>(
        client: &mut HidppClient<T>,
        zone_id: u8,
        r: u8,
        g: u8,
        b: u8,
    ) -> Result<(), HidppError> {
        if zone_id == ZONE_ID_SENTINEL_START || zone_id == ZONE_ID_SENTINEL_END {
            return Err(HidppError::InvalidData(format!(
                "per-key zone ID 0x{zone_id:02X} is an end-of-list sentinel"
            )));
        }

        let mut zones = [0u8; 16];
        zones[..4].copy_from_slice(&[zone_id, r, g, b]);
        client.request_feature(FEATURE_ID, FN_SET_INDIVIDUAL_RGB_ZONES, &zones)?;

        let mut frame = [0u8; 16];
        frame[0] = 0;
        client.request_feature(FEATURE_ID, FN_FRAME_END, &frame)?;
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
        client.features_mut().insert(FEATURE_ID, 9);
        client
    }

    #[test]
    fn stages_single_zone_and_commits_frame() {
        let mut client = client(|req| req.reply(&[]));
        PerKeyIllumination::set_color(&mut client, 4, 0x11, 0x22, 0x33).unwrap();

        let written = client.transport().written();
        assert_eq!(written.len(), 2);

        let staged = &written[0];
        assert_eq!(staged.function_id(), FN_SET_INDIVIDUAL_RGB_ZONES);
        assert_eq!(
            &staged.params()[..16],
            &[4, 0x11, 0x22, 0x33, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
        );

        let commit = &written[1];
        assert_eq!(commit.function_id(), FN_FRAME_END);
        assert_eq!(&commit.params()[..16], &[0u8; 16]);
    }

    #[test]
    fn rejects_sentinel_zone_ids_before_writing() {
        for zone in [ZONE_ID_SENTINEL_START, ZONE_ID_SENTINEL_END] {
            let mut client = client(|req| req.reply(&[]));
            assert!(matches!(
                PerKeyIllumination::set_color(&mut client, zone, 1, 2, 3),
                Err(HidppError::InvalidData(_))
            ));
            assert!(client.transport().written().is_empty());
        }
    }

    #[test]
    fn staging_failure_does_not_commit() {
        let mut client = client(|req| match req.function_id() {
            FN_SET_INDIVIDUAL_RGB_ZONES => {
                Err(HidppError::InvalidData("staging rejected".into()))
            }
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        assert!(PerKeyIllumination::set_color(&mut client, 7, 1, 2, 3).is_err());
        let written = client.transport().written();
        assert_eq!(written.len(), 1);
        assert_eq!(written[0].function_id(), FN_SET_INDIVIDUAL_RGB_ZONES);
    }
}

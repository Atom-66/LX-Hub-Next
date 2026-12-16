//! HID++ 2.0 feature 0x0003 – DeviceFwVersion.
//!
//! Functions: 0 `getCount()` → entity count, 1 `getFwInfo(entityIdx)` → long reply:
//! byte 0 = kind (low nibble), bytes 1..4 = 3-char ASCII name (firmware/bootloader),
//! byte 4 = major version, byte 5 = minor version, bytes 6..8 = build (big-endian).
//! For hardware entities (kind 2) byte 1 carries the hardware revision.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::{be_u16, require_params};
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x0003;

const FN_GET_COUNT: u8 = 0;
const FN_GET_FW_INFO: u8 = 1;

/// Kind of firmware entity, encoded in the low nibble of reply byte 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirmwareKind {
    Firmware,
    Bootloader,
    Hardware,
    Other(u8),
}

impl FirmwareKind {
    pub fn from_nibble(value: u8) -> Self {
        match value & 0x0F {
            0 => FirmwareKind::Firmware,
            1 => FirmwareKind::Bootloader,
            2 => FirmwareKind::Hardware,
            other => FirmwareKind::Other(other),
        }
    }
}

/// Decoded `getFwInfo` reply for a single entity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FirmwareInfo {
    pub index: u8,
    pub kind: FirmwareKind,
    /// Three-character ASCII entity name (empty for hardware entities).
    pub name: String,
    pub major: u8,
    pub minor: u8,
    pub build: u16,
}

impl FirmwareInfo {
    /// Human-readable version string (`"MM.mm"`, `"MM.mm.Bbbbb"`, or the hardware revision).
    pub fn version_string(&self) -> String {
        match self.kind {
            FirmwareKind::Hardware => self.major.to_string(),
            FirmwareKind::Firmware | FirmwareKind::Bootloader => {
                if self.build == 0 {
                    format!("{:02X}.{:02X}", self.major, self.minor)
                } else {
                    format!("{:02X}.{:02X}.B{:04X}", self.major, self.minor, self.build)
                }
            }
            FirmwareKind::Other(_) => String::new(),
        }
    }
}

/// Handler namespace for feature 0x0003.
pub struct DeviceFwVersion;

impl DeviceFwVersion {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getCount()` – number of firmware entities.
    pub fn entity_count<T: Transport>(client: &mut HidppClient<T>) -> Result<u8, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_COUNT, &[])?;
        reply
            .params()
            .first()
            .copied()
            .ok_or_else(|| HidppError::InvalidData("DeviceFwVersion.getCount reply is empty".into()))
    }

    /// `getFwInfo(entityIdx)`.
    pub fn firmware_info<T: Transport>(
        client: &mut HidppClient<T>,
        entity_index: u8,
    ) -> Result<FirmwareInfo, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_FW_INFO, &[entity_index])?;
        let params = reply.params();
        require_params(params, 1, "DeviceFwVersion.getFwInfo")?;

        let kind = FirmwareKind::from_nibble(params[0]);
        if kind == FirmwareKind::Hardware {
            require_params(params, 2, "DeviceFwVersion.getFwInfo")?;
            return Ok(FirmwareInfo {
                index: entity_index,
                kind,
                name: String::new(),
                major: params[1],
                minor: 0,
                build: 0,
            });
        }
        require_params(params, 8, "DeviceFwVersion.getFwInfo")?;

        let name = String::from_utf8_lossy(&params[1..4])
            .trim_end_matches('\0')
            .trim()
            .to_string();
        Ok(FirmwareInfo {
            index: entity_index,
            kind,
            name,
            major: params[4],
            minor: params[5],
            build: be_u16(params, 6)?,
        })
    }

    /// Reads every firmware entity in index order.
    pub fn all_firmware_info<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<Vec<FirmwareInfo>, HidppError> {
        let count = Self::entity_count(client)?;
        let mut out = Vec::with_capacity(count as usize);
        for index in 0..count {
            out.push(Self::firmware_info(client, index)?);
        }
        Ok(out)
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
        client.features_mut().insert(FEATURE_ID, 4);
        client
    }

    #[test]
    fn reads_firmware_entity() {
        let mut client = client(|req| match req.function_id() {
            0 => req.reply(&[1]),
            1 => {
                assert_eq!(req.params()[0], 0);
                req.reply(&[0x00, b'P', b'M', b'K', 0x01, 0x02, 0x00, 0x05])
            }
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        let info = DeviceFwVersion::firmware_info(&mut client, 0).unwrap();
        assert_eq!(info.kind, FirmwareKind::Firmware);
        assert_eq!(info.name, "PMK");
        assert_eq!(info.version_string(), "01.02.B0005");
    }

    #[test]
    fn reads_bootloader_and_hardware_entities() {
        let mut bootloader = client(|req| req.reply(&[0x01, b'B', b'L', b' ', 0x03, 0x04, 0x00, 0x00]));
        let info = DeviceFwVersion::firmware_info(&mut bootloader, 0).unwrap();
        assert_eq!(info.kind, FirmwareKind::Bootloader);
        assert_eq!(info.version_string(), "03.04");

        let mut hardware = client(|req| req.reply(&[0x02, 0x07]));
        let info = DeviceFwVersion::firmware_info(&mut hardware, 0).unwrap();
        assert_eq!(info.kind, FirmwareKind::Hardware);
        assert_eq!(info.major, 7);
        assert_eq!(info.version_string(), "7");
    }

    #[test]
    fn iterates_all_entities() {
        let mut client = client(|req| match req.function_id() {
            0 => req.reply(&[2]),
            1 => match req.params()[0] {
                0 => req.reply(&[0x00, b'P', b'M', b'K', 1, 2, 0, 0]),
                1 => req.reply(&[0x02, 5]),
                _ => Err(HidppError::InvalidData("bad entity index".into())),
            },
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        let all = DeviceFwVersion::all_firmware_info(&mut client).unwrap();
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].name, "PMK");
        assert_eq!(all[1].kind, FirmwareKind::Hardware);
        assert_eq!(all[1].major, 5);
    }

    #[test]
    fn short_reply_is_rejected() {
        let mut client = client(|req| req.reply(&[0x00, 1, 2]));
        assert!(matches!(
            DeviceFwVersion::firmware_info(&mut client, 0),
            Err(HidppError::InvalidData(_))
        ));
    }
}

//! HID++ 2.0 feature 0x0005 – DeviceName.
//!
//! Functions: 0 `getNameLength()` → byte count, 1 `getName(offset)` → UTF-8 name
//! fragment starting at `offset`, 2 `getDeviceType()` → device kind byte.
//! Replies to `getName` may be short (3 bytes) or long (16 bytes); the name is
//! assembled by advancing the offset by the received fragment length.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x0005;

const FN_GET_NAME_LENGTH: u8 = 0;
const FN_GET_NAME: u8 = 1;
const FN_GET_DEVICE_TYPE: u8 = 2;

/// Device kind reported by `getDeviceType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceType {
    Keyboard,
    RemoteControl,
    Numpad,
    Mouse,
    Touchpad,
    Trackball,
    Presenter,
    Receiver,
    Unknown(u8),
}

impl DeviceType {
    pub fn from_byte(value: u8) -> Self {
        match value {
            0 => DeviceType::Keyboard,
            1 => DeviceType::RemoteControl,
            2 => DeviceType::Numpad,
            3 => DeviceType::Mouse,
            4 => DeviceType::Touchpad,
            5 => DeviceType::Trackball,
            6 => DeviceType::Presenter,
            7 => DeviceType::Receiver,
            other => DeviceType::Unknown(other),
        }
    }
}

/// Handler namespace for feature 0x0005.
pub struct DeviceName;

impl DeviceName {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getNameLength()` – length of the UTF-8 device name in bytes.
    pub fn name_length<T: Transport>(client: &mut HidppClient<T>) -> Result<u8, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_NAME_LENGTH, &[])?;
        reply.params().first().copied().ok_or_else(|| {
            HidppError::InvalidData("DeviceName.getNameLength reply is empty".into())
        })
    }

    /// Reads the full device name, requesting fragments until `name_length` bytes arrive.
    pub fn name<T: Transport>(client: &mut HidppClient<T>) -> Result<String, HidppError> {
        let length = Self::name_length(client)? as usize;
        if length == 0 {
            return Ok(String::new());
        }

        let mut bytes = Vec::with_capacity(length);
        while bytes.len() < length {
            let offset = u8::try_from(bytes.len())
                .map_err(|_| HidppError::InvalidData("device name exceeds 255 bytes".into()))?;
            let reply = client.request_feature(FEATURE_ID, FN_GET_NAME, &[offset])?;
            let fragment = reply.params();
            if fragment.is_empty() {
                return Err(HidppError::InvalidData(
                    "DeviceName.getName returned an empty fragment".into(),
                ));
            }
            let remaining = length - bytes.len();
            let take = remaining.min(fragment.len());
            bytes.extend_from_slice(&fragment[..take]);
        }

        String::from_utf8(bytes).map_err(|err| {
            HidppError::InvalidData(format!("device name is not valid UTF-8: {err}"))
        })
    }

    /// `getDeviceType()`.
    pub fn device_type<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<DeviceType, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_DEVICE_TYPE, &[])?;
        let value = *reply.params().first().ok_or_else(|| {
            HidppError::InvalidData("DeviceName.getDeviceType reply is empty".into())
        })?;
        Ok(DeviceType::from_byte(value))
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
        client.features_mut().insert(FEATURE_ID, 2);
        client
    }

    #[test]
    fn assembles_name_from_short_fragments() {
        let name = b"G502 HERO";
        let mut client = client(move |req| match req.function_id() {
            0 => req.reply(&[name.len() as u8]),
            1 => {
                let offset = req.params()[0] as usize;
                let end = (offset + 3).min(name.len());
                req.reply(&name[offset.min(name.len())..end])
            }
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        assert_eq!(DeviceName::name(&mut client).unwrap(), "G502 HERO");
    }

    #[test]
    fn assembles_name_from_long_fragments() {
        let name = b"Logitech G502 X PLUS";
        let mut client = client(move |req| match req.function_id() {
            0 => req.reply(&[name.len() as u8]),
            1 => {
                let offset = req.params()[0] as usize;
                let end = (offset + 16).min(name.len());
                req.reply(&name[offset.min(name.len())..end])
            }
            _ => Err(HidppError::InvalidData("unexpected function".into())),
        });
        assert_eq!(
            DeviceName::name(&mut client).unwrap(),
            "Logitech G502 X PLUS"
        );
    }

    #[test]
    fn maps_device_type_bytes() {
        let mut mouse = client(|req| req.reply(&[3]));
        assert_eq!(
            DeviceName::device_type(&mut mouse).unwrap(),
            DeviceType::Mouse
        );
        let mut other = client(|req| req.reply(&[0x7F]));
        assert_eq!(
            DeviceName::device_type(&mut other).unwrap(),
            DeviceType::Unknown(0x7F)
        );
    }
}

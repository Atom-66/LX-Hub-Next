//! HID++ 2.0 feature 0x1004 – UnifiedBattery.
//!
//! Functions: 0 `getCapabilities()` → byte 0 = supported level bitmask
//! (bit0 critical, bit1 low, bit2 good, bit3 full), byte 1 = flags
//! (bit0 rechargeable, bit1 state-of-charge percentage supported);
//! 1 `getStatus()` → byte 0 = state of charge percent (0 = unknown),
//! byte 1 = level bitmask, byte 2 = charging status, byte 3 = external power status.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::require_params;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x1004;

const FN_GET_CAPABILITIES: u8 = 0;
const FN_GET_STATUS: u8 = 1;

pub const LEVEL_CRITICAL: u8 = 0x01;
pub const LEVEL_LOW: u8 = 0x02;
pub const LEVEL_GOOD: u8 = 0x04;
pub const LEVEL_FULL: u8 = 0x08;

pub const FLAG_RECHARGEABLE: u8 = 0x01;
pub const FLAG_STATE_OF_CHARGE: u8 = 0x02;

/// Capabilities reported by UnifiedBattery.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryCapabilities {
    pub supported_levels: u8,
    pub flags: u8,
}

impl BatteryCapabilities {
    pub fn supports_percentage(&self) -> bool {
        self.flags & FLAG_STATE_OF_CHARGE != 0
    }

    pub fn rechargeable(&self) -> bool {
        self.flags & FLAG_RECHARGEABLE != 0
    }
}

/// Coarse battery level derived from the level bitmask.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BatteryLevel {
    Critical,
    Low,
    Good,
    Full,
    Unknown,
}

impl BatteryLevel {
    pub fn from_flags(flags: u8) -> Self {
        if flags & LEVEL_FULL != 0 {
            BatteryLevel::Full
        } else if flags & LEVEL_GOOD != 0 {
            BatteryLevel::Good
        } else if flags & LEVEL_LOW != 0 {
            BatteryLevel::Low
        } else if flags & LEVEL_CRITICAL != 0 {
            BatteryLevel::Critical
        } else {
            BatteryLevel::Unknown
        }
    }
}

/// Charging state reported in status byte 2.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChargeState {
    Discharging,
    Charging,
    ChargingSlow,
    Full,
    Error,
    Unknown(u8),
}

impl ChargeState {
    pub fn from_byte(value: u8) -> Self {
        match value {
            0 => ChargeState::Discharging,
            1 => ChargeState::Charging,
            2 => ChargeState::ChargingSlow,
            3 => ChargeState::Full,
            4 => ChargeState::Error,
            other => ChargeState::Unknown(other),
        }
    }
}

/// Snapshot returned by `getStatus()`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatteryStatus {
    pub state_of_charge: u8,
    pub level: BatteryLevel,
    pub charge_state: ChargeState,
    pub external_power: u8,
}

impl BatteryStatus {
    pub fn reading(self, caps: BatteryCapabilities) -> lxhub_core::BatteryReading {
        use lxhub_core::BatteryStatus as Status;
        let status = match self.charge_state {
            ChargeState::Charging | ChargeState::ChargingSlow => Status::Charging,
            ChargeState::Full => Status::Full,
            ChargeState::Discharging if self.level == BatteryLevel::Critical => Status::Critical,
            ChargeState::Discharging => Status::Discharging,
            ChargeState::Error | ChargeState::Unknown(_) => Status::Unknown,
        };
        lxhub_core::BatteryReading {
            percent: (caps.supports_percentage() && self.state_of_charge != 0)
                .then_some(self.state_of_charge.min(100)),
            status,
        }
    }
}

/// Handler namespace for feature 0x1004.
pub struct UnifiedBattery;

impl UnifiedBattery {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    pub fn reading<T: Transport>(
        client: &mut HidppClient<T>,
        cached: &mut Option<BatteryCapabilities>,
    ) -> Option<lxhub_core::BatteryReading> {
        if !client.features().contains(UnifiedBattery::FEATURE_ID) {
            return None;
        }
        let caps = match *cached {
            Some(caps) => caps,
            None => *cached.insert(UnifiedBattery::capabilities(client).ok()?),
        };
        Some(UnifiedBattery::status(client).ok()?.reading(caps))
    }

    pub fn capabilities<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<BatteryCapabilities, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_CAPABILITIES, &[])?;
        let params = reply.params();
        require_params(params, 2, "UnifiedBattery.getCapabilities")?;
        Ok(BatteryCapabilities {
            supported_levels: params[0],
            flags: params[1],
        })
    }

    pub fn status<T: Transport>(client: &mut HidppClient<T>) -> Result<BatteryStatus, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_STATUS, &[])?;
        let params = reply.params();
        require_params(params, 3, "UnifiedBattery.getStatus")?;
        Ok(BatteryStatus {
            state_of_charge: params[0],
            level: BatteryLevel::from_flags(params[1]),
            charge_state: ChargeState::from_byte(params[2]),
            external_power: params.get(3).copied().unwrap_or(0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::client::HidppClient;
    use crate::framing::{DEVICE_INDEX_DIRECT, Report};
    use crate::transport::MockTransport;

    #[test]
    fn wired_device_without_battery_needs_no_io() {
        let transport = MockTransport::new(|_| panic!("unexpected battery request"));
        let mut client = HidppClient::new(transport, DEVICE_INDEX_DIRECT);
        assert_eq!(UnifiedBattery::reading(&mut client, &mut None), None);
    }

    #[test]
    fn readings_follow_charge_transitions_and_percentage_capabilities() {
        use lxhub_core::BatteryStatus as Status;
        let mut caps = BatteryCapabilities {
            supported_levels: 0,
            flags: FLAG_STATE_OF_CHARGE,
        };
        let mut raw = BatteryStatus {
            state_of_charge: 145,
            level: BatteryLevel::Critical,
            charge_state: ChargeState::Discharging,
            external_power: 0,
        };
        assert_eq!(raw.reading(caps).percent, Some(100));
        assert_eq!(raw.reading(caps).status, Status::Critical);
        for (byte, status) in [
            (1, Status::Charging),
            (2, Status::Charging),
            (3, Status::Full),
            (4, Status::Unknown),
        ] {
            raw.charge_state = ChargeState::from_byte(byte);
            assert_eq!(raw.reading(caps).status, status);
        }
        raw.state_of_charge = 0;
        assert_eq!(raw.reading(caps).percent, None);
        caps.flags = 0;
        raw.state_of_charge = 74;
        assert_eq!(raw.reading(caps).percent, None);
    }

    fn client<F>(handler: F) -> HidppClient<MockTransport>
    where
        F: FnMut(&Report) -> Result<Report, HidppError> + Send + 'static,
    {
        let mut client = HidppClient::new(MockTransport::new(handler), DEVICE_INDEX_DIRECT);
        client.features_mut().insert(FEATURE_ID, 5);
        client
    }

    #[test]
    fn parses_capabilities() {
        let mut client = client(|req| {
            assert_eq!(req.function_id(), 0);
            req.reply(&[0x0F, FLAG_RECHARGEABLE | FLAG_STATE_OF_CHARGE])
        });
        let caps = UnifiedBattery::capabilities(&mut client).unwrap();
        assert_eq!(caps.supported_levels, 0x0F);
        assert!(caps.supports_percentage());
        assert!(caps.rechargeable());
    }

    #[test]
    fn parses_status() {
        let mut client = client(|req| {
            assert_eq!(req.function_id(), 1);
            req.reply(&[87, LEVEL_GOOD, 1, 0])
        });
        let status = UnifiedBattery::status(&mut client).unwrap();
        assert_eq!(status.state_of_charge, 87);
        assert_eq!(status.level, BatteryLevel::Good);
        assert_eq!(status.charge_state, ChargeState::Charging);
        assert_eq!(status.external_power, 0);
    }

    #[test]
    fn maps_all_levels_and_charge_states() {
        assert_eq!(BatteryLevel::from_flags(LEVEL_FULL), BatteryLevel::Full);
        assert_eq!(BatteryLevel::from_flags(LEVEL_GOOD), BatteryLevel::Good);
        assert_eq!(BatteryLevel::from_flags(LEVEL_LOW), BatteryLevel::Low);
        assert_eq!(
            BatteryLevel::from_flags(LEVEL_CRITICAL),
            BatteryLevel::Critical
        );
        assert_eq!(BatteryLevel::from_flags(0), BatteryLevel::Unknown);
        assert_eq!(ChargeState::from_byte(3), ChargeState::Full);
        assert_eq!(ChargeState::from_byte(4), ChargeState::Error);
        assert_eq!(ChargeState::from_byte(9), ChargeState::Unknown(9));
    }

    #[test]
    fn short_status_reply_is_zero_padded() {
        // Short reports carry 3 parameter bytes; the missing external-power
        // byte is treated as 0.
        let mut client = client(|req| req.reply(&[50, LEVEL_LOW]));
        let status = UnifiedBattery::status(&mut client).unwrap();
        assert_eq!(status.state_of_charge, 50);
        assert_eq!(status.level, BatteryLevel::Low);
        assert_eq!(status.external_power, 0);
    }
}

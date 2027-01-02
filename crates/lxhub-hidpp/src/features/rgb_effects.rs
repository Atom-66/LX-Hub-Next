//! HID++ 2.0 feature 0x8071 – RgbEffects.
//!
//! Modern per-cluster RGB effect engine (successor to `ColorLedEffects` 0x8070)
//! used by the G502 X PLUS and newer Logitech G mice and keyboards. The wire
//! layout follows the public HID++ 0x8071 layout (multi-byte fields are
//! big-endian unless noted):
//!
//! - 0 `getInfo` is polymorphic on its parameters:
//!   - `[0xFF, 0xFF, 0x00]` device info -> byte 2 = cluster count, bytes 3..5 =
//!     NV capabilities (BE), bytes 5..7 = extended capabilities (BE), byte 7 =
//!     multicluster effect count.
//!   - `[cluster, 0xFF, 0x00]` cluster info -> long reply echoing the cluster:
//!     byte 0 = cluster index, bytes 2..4 = location (BE), byte 4 = effect
//!     count, byte 5 = display persistency capabilities, byte 6 = effect
//!     persistency supported, byte 7 = multi-LED patterns supported.
//!   - `[cluster, effect, 0x00]` effect info -> bytes 0/1 = indices, bytes 2..4
//!     = effect id (BE), bytes 4..6 = capabilities, bytes 6..8 = period (BE).
//! - 1 `setRgbClusterEffect(cluster, effectIndex, params[10], persistence,
//!   powerMode)` -> long request where byte 12 packs `persistence | (powerMode
//!   << 2)`. Requires software control (function 5, `ALL_CLUSTERS` bit).
//! - 2 `setMultiLedClusterPattern`, 3 `getNvConfig`/`setNvConfig`, 4 LED bin
//!   info, 5 `getSwControl`/`setSwControl` (`[get/set, control, events]`),
//!   6 `setEffectSyncCorrection`, 7 power-mode config, 8 power mode, 9 shutdown.
//!
//! All multi-byte fields are big-endian.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::{be_u16, require_params};
use crate::framing::ReportId;
use crate::led::EFFECT_PARAM_COUNT;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x8071;

const FN_GET_INFO: u8 = 0;
const FN_SET_CLUSTER_EFFECT: u8 = 1;
const FN_SET_MULTI_LED_PATTERN: u8 = 2;
const FN_GET_SET_NV_CONFIG: u8 = 3;
const FN_GET_SET_LED_BIN: u8 = 4;
const FN_GET_SET_SW_CONTROL: u8 = 5;
const FN_SET_SYNC_CORRECTION: u8 = 6;
const FN_POWER_MODE_CONFIG: u8 = 7;
const FN_POWER_MODE: u8 = 8;
const FN_SHUTDOWN: u8 = 9;

/// `0xFF` cluster index – all clusters / multi-cluster context.
pub const ALL_CLUSTERS: u8 = 0xFF;
/// `0xFF` effect index – queries the cluster or device level in `getInfo`.
pub const ALL_EFFECTS: u8 = 0xFF;
/// Type-of-info selector for the general-info replies.
const TYPE_GENERAL_INFO: u8 = 0x00;

const GET: u8 = 0;
const SET: u8 = 1;

/// Bit offset of the power-mode target in `setRgbClusterEffect` flags byte.
const POWER_TARGET_SHIFT: u8 = 2;

/// Software-control flags for `manageSwControl` (function 5).
pub const SW_CONTROL_ALL_CLUSTERS: u8 = 1 << 0;
pub const SW_CONTROL_POWER_MODES: u8 = 1 << 1;

/// Event-notification flags for `manageSwControl` (function 5).
pub const EVENT_EFFECTS_SYNC: u8 = 1 << 0;
pub const EVENT_USER_ACTIVITY: u8 = 1 << 1;
pub const EVENT_NO_USER_ACTIVITY_TIMEOUT: u8 = 1 << 2;

/// Persistence bits packed into the low two bits of `setRgbClusterEffect`.
pub const PERSISTENCE_VOLATILE: u8 = 1 << 0;
pub const PERSISTENCE_NON_VOLATILE: u8 = 1 << 1;

/// Extended capability bits from `getInfo`.
pub const EXT_CAP_GET_ZONE_EFFECT: u16 = 1 << 0;
pub const EXT_CAP_SET_LED_BIN_INFO: u16 = 1 << 2;
pub const EXT_CAP_MONOCHROME_ONLY: u16 = 1 << 3;
pub const EXT_CAP_NO_EFFECT_SYNC: u16 = 1 << 4;
pub const EXT_CAP_SHUTDOWN: u16 = 1 << 5;
pub const EXT_CAP_CLUSTER_CHANGED_EVENT: u16 = 1 << 6;

/// Non-volatile capability bits from `getInfo`.
pub const NV_CAP_BOOT_UP_EFFECT: u16 = 1 << 0;
pub const NV_CAP_DEMO: u16 = 1 << 1;
pub const NV_CAP_USER_DEMO_MODE: u16 = 1 << 2;
pub const NV_CAP_EVENTS_DISPLAY: u16 = 1 << 3;
pub const NV_CAP_ACTIVE_DIMMING: u16 = 1 << 4;
pub const NV_CAP_RAMP_DOWN_TO_OFF: u16 = 1 << 5;
pub const NV_CAP_SHUTDOWN_EFFECT: u16 = 1 << 6;

/// Power-mode target an effect applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum PowerModeTarget {
    FullPower = 0,
    PowerSave = 1,
}

/// Overall RGB power mode (function 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum RgbPowerMode {
    FullRgb = 1,
    PowerSave = 2,
    PowerOff = 3,
}

impl RgbPowerMode {
    pub fn from_u8(value: u8) -> Option<Self> {
        match value {
            1 => Some(Self::FullRgb),
            2 => Some(Self::PowerSave),
            3 => Some(Self::PowerOff),
            _ => None,
        }
    }
}

/// Reply of the device-wide `getInfo()` query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbEffectsInfo {
    pub cluster_count: u8,
    pub nv_capabilities: u16,
    pub ext_capabilities: u16,
    pub multicluster_effect_count: u8,
}

/// Reply of the per-cluster `getInfo()` query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbClusterInfo {
    pub index: u8,
    pub location: u16,
    pub effect_count: u8,
    pub display_persistency: u8,
    pub effect_persistency: bool,
    pub multiled_pattern: bool,
}

/// Reply of the per-effect `getInfo()` query.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbEffectInfo {
    pub cluster: u8,
    pub effect_index: u8,
    pub effect_id: u16,
    pub capabilities: u16,
    pub period_ms: u16,
}

/// Software control and event notification flags from function 5.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbSwControl {
    pub control: u8,
    pub events: u8,
}

/// Non-volatile configuration entry (function 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbNvConfig {
    pub capability: u16,
    pub state: u8,
    pub params: [u8; 6],
}

/// Power-mode configuration (function 7).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbPowerModeConfig {
    pub flags: u16,
    pub no_activity_timeout_to_power_save: u16,
    pub no_activity_timeout_to_off: u16,
}

impl RgbPowerModeConfig {
    pub fn from_payload(payload: &[u8]) -> Result<Self, HidppError> {
        require_params(payload, 7, "RgbEffects.getPowerModeConfig")?;
        Ok(Self {
            flags: be_u16(payload, 1)?,
            no_activity_timeout_to_power_save: be_u16(payload, 3)?,
            no_activity_timeout_to_off: be_u16(payload, 5)?,
        })
    }
}

/// Handler namespace for feature 0x8071.
pub struct RgbEffects;

impl RgbEffects {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getInfo()` – the device-wide RGB effects overview.
    pub fn get_info<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<RgbEffectsInfo, HidppError> {
        let reply = client.request_feature(
            FEATURE_ID,
            FN_GET_INFO,
            &[ALL_CLUSTERS, ALL_EFFECTS, TYPE_GENERAL_INFO],
        )?;
        let params = reply.params();
        require_params(params, 8, "RgbEffects.getInfo")?;
        Ok(RgbEffectsInfo {
            cluster_count: params[2],
            nv_capabilities: be_u16(params, 3)?,
            ext_capabilities: be_u16(params, 5)?,
            multicluster_effect_count: params[7],
        })
    }

    /// `getClusterInfo(cluster)`. The reply must be long and must echo the
    /// cluster index in byte 0.
    pub fn get_cluster_info<T: Transport>(
        client: &mut HidppClient<T>,
        cluster: u8,
    ) -> Result<RgbClusterInfo, HidppError> {
        let reply = client.request_feature(
            FEATURE_ID,
            FN_GET_INFO,
            &[cluster, ALL_EFFECTS, TYPE_GENERAL_INFO],
        )?;
        if reply.id != ReportId::Long {
            return Err(HidppError::InvalidData(
                "RgbEffects.getClusterInfo reply was short".into(),
            ));
        }
        let params = reply.params();
        require_params(params, 8, "RgbEffects.getClusterInfo")?;
        if params[0] != cluster {
            return Err(HidppError::InvalidData(format!(
                "RgbEffects.getClusterInfo echoed cluster {}, expected {cluster}",
                params[0]
            )));
        }
        Ok(RgbClusterInfo {
            index: params[0],
            location: be_u16(params, 2)?,
            effect_count: params[4],
            display_persistency: params[5],
            effect_persistency: params[6] != 0,
            multiled_pattern: params[7] != 0,
        })
    }

    /// `getEffectInfo(cluster, effect_index)`.
    pub fn get_effect_info<T: Transport>(
        client: &mut HidppClient<T>,
        cluster: u8,
        effect_index: u8,
    ) -> Result<RgbEffectInfo, HidppError> {
        let reply = client.request_feature(
            FEATURE_ID,
            FN_GET_INFO,
            &[cluster, effect_index, TYPE_GENERAL_INFO],
        )?;
        let params = reply.params();
        require_params(params, 8, "RgbEffects.getEffectInfo")?;
        Ok(RgbEffectInfo {
            cluster: params[0],
            effect_index: params[1],
            effect_id: be_u16(params, 2)?,
            capabilities: be_u16(params, 4)?,
            period_ms: be_u16(params, 6)?,
        })
    }

    /// `setRgbClusterEffect(cluster, effect_index, params, persistence,
    /// power_mode)`. The ten effect parameters follow the effect's advertised
    /// id (see [`RgbEffects::get_effect_info`]); byte 12 carries the persistence
    /// bits and power-mode target. Software must hold `ALL_CLUSTERS` control
    /// (function 5) before calling this.
    pub fn set_cluster_effect<T: Transport>(
        client: &mut HidppClient<T>,
        cluster: u8,
        effect_index: u8,
        params: [u8; EFFECT_PARAM_COUNT],
        persistence: u8,
        power_mode: PowerModeTarget,
    ) -> Result<(), HidppError> {
        let mut args = [0u8; 16];
        args[0] = cluster;
        args[1] = effect_index;
        args[2..2 + EFFECT_PARAM_COUNT].copy_from_slice(&params);
        args[12] = persistence | ((power_mode as u8) << POWER_TARGET_SHIFT);
        client.request_feature(FEATURE_ID, FN_SET_CLUSTER_EFFECT, &args)?;
        Ok(())
    }

    /// `setMultiLedClusterPattern(cluster, pattern)`.
    pub fn set_multi_led_cluster_pattern<T: Transport>(
        client: &mut HidppClient<T>,
        cluster: u8,
        pattern: u8,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_SET_MULTI_LED_PATTERN, &[cluster, pattern, 0])?;
        Ok(())
    }

    /// `getNvConfig(capability)` – the reply must be long (its six parameters
    /// are what `setNvConfig` writes back).
    pub fn get_nv_config<T: Transport>(
        client: &mut HidppClient<T>,
        capability: u16,
    ) -> Result<RgbNvConfig, HidppError> {
        let [cap_hi, cap_lo] = capability.to_be_bytes();
        let reply =
            client.request_feature(FEATURE_ID, FN_GET_SET_NV_CONFIG, &[GET, cap_hi, cap_lo])?;
        if reply.id != ReportId::Long {
            return Err(HidppError::InvalidData(
                "RgbEffects.getNvConfig reply was short".into(),
            ));
        }
        let payload = reply.params();
        require_params(payload, 10, "RgbEffects.getNvConfig")?;
        let mut params = [0u8; 6];
        params.copy_from_slice(&payload[4..10]);
        Ok(RgbNvConfig {
            capability: be_u16(payload, 1)?,
            state: payload[3],
            params,
        })
    }

    /// `setNvConfig(config)` – writes EEPROM. Edit a config read from
    /// [`RgbEffects::get_nv_config`] so every other parameter goes back as read.
    pub fn set_nv_config<T: Transport>(
        client: &mut HidppClient<T>,
        config: &RgbNvConfig,
    ) -> Result<(), HidppError> {
        let [cap_hi, cap_lo] = config.capability.to_be_bytes();
        let mut args = [0u8; 16];
        args[..4].copy_from_slice(&[SET, cap_hi, cap_lo, config.state]);
        args[4..10].copy_from_slice(&config.params);
        client.request_feature(FEATURE_ID, FN_GET_SET_NV_CONFIG, &args)?;
        Ok(())
    }

    /// `getLedBinInfo(cluster, led_bin_index, backup)`.
    pub fn get_led_bin_info<T: Transport>(
        client: &mut HidppClient<T>,
        cluster: u8,
        led_bin_index: u8,
        backup: bool,
    ) -> Result<[u8; 8], HidppError> {
        let selector = if backup { 2 } else { GET };
        let reply = client.request_feature(
            FEATURE_ID,
            FN_GET_SET_LED_BIN,
            &[selector, cluster, led_bin_index],
        )?;
        let payload = reply.params();
        require_params(payload, 11, "RgbEffects.getLedBinInfo")?;
        let mut params = [0u8; 8];
        params.copy_from_slice(&payload[3..11]);
        Ok(params)
    }

    /// `setLedBinInfo(cluster, led_bin_index, params)`.
    pub fn set_led_bin_info<T: Transport>(
        client: &mut HidppClient<T>,
        cluster: u8,
        led_bin_index: u8,
        params: [u8; 8],
    ) -> Result<(), HidppError> {
        let mut args = [0u8; 16];
        args[0] = SET;
        args[1] = cluster;
        args[2] = led_bin_index;
        args[3..11].copy_from_slice(&params);
        client.request_feature(FEATURE_ID, FN_GET_SET_LED_BIN, &args)?;
        Ok(())
    }

    /// `getSwControl()` – software control and event-notification flags.
    pub fn get_sw_control<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<RgbSwControl, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_SET_SW_CONTROL, &[GET, 0, 0])?;
        let params = reply.params();
        require_params(params, 3, "RgbEffects.getSwControl")?;
        Ok(RgbSwControl {
            control: params[1],
            events: params[2],
        })
    }

    /// `setSwControl(control, events)` – request layout `[SET, control, events]`.
    ///
    /// The reply must echo all three request fields. A late acknowledgement of
    /// an earlier claim with different flags must not satisfy this write (for
    /// example a restore after a failed claim), so a missing or different echo
    /// is rejected as invalid data.
    pub fn set_sw_control<T: Transport>(
        client: &mut HidppClient<T>,
        control: u8,
        events: u8,
    ) -> Result<(), HidppError> {
        let args = [SET, control, events];
        let reply = client.request_feature(FEATURE_ID, FN_GET_SET_SW_CONTROL, &args)?;
        let params = reply.params();
        if params.len() < 3 || params[..3] != args {
            return Err(HidppError::InvalidData(format!(
                "RgbEffects.setSwControl did not echo the requested flags: requested [1, {control:#04x}, {events:#04x}], got {params:?}"
            )));
        }
        Ok(())
    }

    /// `setEffectSyncCorrection(cluster, drift_ms)` – `ALL_CLUSTERS` targets all
    /// clusters.
    pub fn set_effect_sync_correction<T: Transport>(
        client: &mut HidppClient<T>,
        cluster: u8,
        drift_ms: i16,
    ) -> Result<(), HidppError> {
        let [hi, lo] = drift_ms.to_be_bytes();
        let mut args = [0u8; 16];
        args[..4].copy_from_slice(&[cluster, 0, hi, lo]);
        client.request_feature(FEATURE_ID, FN_SET_SYNC_CORRECTION, &args)?;
        Ok(())
    }

    /// `getPowerModeConfig()`.
    pub fn get_power_mode_config<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<RgbPowerModeConfig, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_POWER_MODE_CONFIG, &[GET, 0, 0])?;
        RgbPowerModeConfig::from_payload(reply.params())
    }

    /// `setPowerModeConfig(config)`.
    pub fn set_power_mode_config<T: Transport>(
        client: &mut HidppClient<T>,
        config: &RgbPowerModeConfig,
    ) -> Result<(), HidppError> {
        let [flags_hi, flags_lo] = config.flags.to_be_bytes();
        let [psave_hi, psave_lo] = config.no_activity_timeout_to_power_save.to_be_bytes();
        let [off_hi, off_lo] = config.no_activity_timeout_to_off.to_be_bytes();
        let mut args = [0u8; 16];
        args[..7].copy_from_slice(&[SET, flags_hi, flags_lo, psave_hi, psave_lo, off_hi, off_lo]);
        client.request_feature(FEATURE_ID, FN_POWER_MODE_CONFIG, &args)?;
        Ok(())
    }

    /// `getPowerMode()`.
    pub fn get_power_mode<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<RgbPowerMode, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_POWER_MODE, &[GET, 0, 0])?;
        let params = reply.params();
        require_params(params, 2, "RgbEffects.getPowerMode")?;
        RgbPowerMode::from_u8(params[1])
            .ok_or_else(|| HidppError::InvalidData(format!("unknown RGB power mode {}", params[1])))
    }

    /// `setPowerMode(mode)` – requires `SW_CONTROL_POWER_MODES`.
    pub fn set_power_mode<T: Transport>(
        client: &mut HidppClient<T>,
        mode: RgbPowerMode,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_POWER_MODE, &[SET, mode as u8, 0])?;
        Ok(())
    }

    /// `shutdown()` – only when [`EXT_CAP_SHUTDOWN`] is advertised.
    pub fn shutdown<T: Transport>(client: &mut HidppClient<T>) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_SHUTDOWN, &[0, 0, 0])?;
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
        client.features_mut().insert(FEATURE_ID, 8);
        client
    }

    #[test]
    fn parses_info_cluster_and_effect_replies() {
        let mut client = client(|req| {
            let params = req.params();
            match (params.first(), params.get(1)) {
                (Some(0xFF), Some(0xFF)) => {
                    req.reply_long(&[0xFF, 0xFF, 2, 0x00, 0x01, 0x00, 0x21, 3])
                }
                (Some(1), Some(0xFF)) => req.reply_long(&[1, 0xFF, 0x00, 0x03, 4, 0x05, 1, 0]),
                (Some(1), Some(2)) => req.reply_long(&[1, 2, 0x00, 0x0A, 0x00, 0x01, 0x0F, 0xA0]),
                _ => Err(HidppError::InvalidData("unexpected query".into())),
            }
        });

        let info = RgbEffects::get_info(&mut client).unwrap();
        assert_eq!(info.cluster_count, 2);
        assert_eq!(info.nv_capabilities, 0x0001);
        assert_eq!(info.ext_capabilities, 0x0021);
        assert_eq!(info.multicluster_effect_count, 3);

        let cluster = RgbEffects::get_cluster_info(&mut client, 1).unwrap();
        assert_eq!(cluster.index, 1);
        assert_eq!(cluster.location, 3);
        assert_eq!(cluster.effect_count, 4);
        assert_eq!(cluster.display_persistency, 5);
        assert!(cluster.effect_persistency);
        assert!(!cluster.multiled_pattern);

        let effect = RgbEffects::get_effect_info(&mut client, 1, 2).unwrap();
        assert_eq!(effect.effect_id, 0x000A);
        assert_eq!(effect.capabilities, 0x0001);
        assert_eq!(effect.period_ms, 0x0FA0);
    }

    #[test]
    fn cluster_info_requires_long_echoed_reply() {
        let mut short = client(|req| req.reply_short(&[1, 0, 0]));
        assert!(matches!(
            RgbEffects::get_cluster_info(&mut short, 1),
            Err(HidppError::InvalidData(_))
        ));
        let mut wrong = client(|req| req.reply_long(&[2, 0xFF, 0, 3, 4, 5, 6, 7]));
        assert!(matches!(
            RgbEffects::get_cluster_info(&mut wrong, 1),
            Err(HidppError::InvalidData(_))
        ));
    }

    #[test]
    fn set_cluster_effect_sets_persistence_and_power_flags_byte() {
        let mut client = client(|req| req.reply(&[]));
        let params = crate::led::effect_params(&lxhub_core::LightingEffect::Static(
            lxhub_core::RgbColor::new(34, 211, 238),
        ));
        RgbEffects::set_cluster_effect(
            &mut client,
            3,
            1,
            params,
            PERSISTENCE_VOLATILE,
            PowerModeTarget::FullPower,
        )
        .unwrap();

        let request = client.transport().last_written().unwrap();
        assert_eq!(request.function_id(), FN_SET_CLUSTER_EFFECT);
        assert_eq!(request.params()[0], 3);
        assert_eq!(request.params()[1], 1);
        assert_eq!(&request.params()[2..5], &[34, 211, 238]);
        assert_eq!(&request.params()[5..12], &[0u8; 7]);
        assert_eq!(request.params()[12], PERSISTENCE_VOLATILE);

        RgbEffects::set_cluster_effect(
            &mut client,
            3,
            1,
            params,
            PERSISTENCE_NON_VOLATILE,
            PowerModeTarget::PowerSave,
        )
        .unwrap();
        assert_eq!(
            client.transport().last_written().unwrap().params()[12],
            PERSISTENCE_NON_VOLATILE | (1 << POWER_TARGET_SHIFT)
        );
    }

    #[test]
    fn sw_control_uses_get_set_selector_with_flags_and_events() {
        let mut client = client(|req| match req.params()[0] {
            GET => req.reply(&[GET, 0x82, 0x45]),
            _ => req.reply(&[req.params()[0], req.params()[1], req.params()[2]]),
        });
        let state = RgbEffects::get_sw_control(&mut client).unwrap();
        assert_eq!(state.control, 0x82);
        assert_eq!(state.events, 0x45);

        RgbEffects::set_sw_control(&mut client, 0x83, 0x45).unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(request.function_id(), FN_GET_SET_SW_CONTROL);
        assert_eq!(&request.params()[..3], &[SET, 0x83, 0x45]);
    }

    #[test]
    fn set_sw_control_rejects_a_missing_or_mismatched_echo() {
        let mut silent =
            client(|req| req.reply(&[]));
        let err = RgbEffects::set_sw_control(&mut silent, 0x83, 0x45).unwrap_err();
        assert!(err.to_string().contains("did not echo"), "{err}");

        let mut stale =
            client(|req| req.reply(&[SET, 0x82, 0x45]));
        let err = RgbEffects::set_sw_control(&mut stale, 0x83, 0x45).unwrap_err();
        assert!(err.to_string().contains("did not echo"), "{err}");
    }

    #[test]
    fn nv_config_round_trips_all_parameters() {
        let mut client = client(|req| match req.params()[0] {
            GET => req.reply_long(&[GET, 0x00, 0x01, 1, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66]),
            _ => req.reply(&[]),
        });
        let mut config = RgbEffects::get_nv_config(&mut client, NV_CAP_BOOT_UP_EFFECT).unwrap();
        assert_eq!(config.params, [0x11, 0x22, 0x33, 0x44, 0x55, 0x66]);
        assert_eq!(config.state, 1);
        config.state = 2;
        RgbEffects::set_nv_config(&mut client, &config).unwrap();
        let request = client.transport().last_written().unwrap();
        assert_eq!(
            &request.params()[..10],
            &[SET, 0x00, 0x01, 2, 0x11, 0x22, 0x33, 0x44, 0x55, 0x66]
        );
    }

    #[test]
    fn power_mode_and_shutdown_wire_layouts() {
        let mut client = client(|req| match req.function_id() {
            FN_POWER_MODE_CONFIG => {
                if req.params()[0] == GET {
                    req.reply_long(&[GET, 0x00, 0x03, 0x00, 0x3C, 0x00, 0x78])
                } else {
                    req.reply(&[])
                }
            }
            FN_POWER_MODE => {
                if req.params()[0] == GET {
                    req.reply(&[GET, 1, 0])
                } else {
                    req.reply(&[])
                }
            }
            _ => req.reply(&[]),
        });
        let config = RgbEffects::get_power_mode_config(&mut client).unwrap();
        assert_eq!(config.flags, 3);
        assert_eq!(config.no_activity_timeout_to_power_save, 60);
        assert_eq!(config.no_activity_timeout_to_off, 120);
        RgbEffects::set_power_mode_config(&mut client, &config).unwrap();
        assert_eq!(
            &client.transport().last_written().unwrap().params()[..7],
            &[SET, 0, 3, 0, 60, 0, 120]
        );

        assert_eq!(
            RgbEffects::get_power_mode(&mut client).unwrap(),
            RgbPowerMode::FullRgb
        );
        RgbEffects::set_power_mode(&mut client, RgbPowerMode::PowerSave).unwrap();
        assert_eq!(
            &client.transport().last_written().unwrap().params()[..3],
            &[SET, 2, 0]
        );

        RgbEffects::shutdown(&mut client).unwrap();
        assert_eq!(
            client.transport().last_written().unwrap().function_id(),
            FN_SHUTDOWN
        );
    }
}
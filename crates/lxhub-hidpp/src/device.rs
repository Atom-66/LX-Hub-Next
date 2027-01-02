//! High-level device facade combining feature discovery and feature handlers.

use lxhub_core::{LightingEffect, PollingRate, Profile};

use crate::client::{FeatureTable, HidppClient};
use crate::error::HidppError;
use crate::features::backlight::{
    Backlight, BacklightChange, BacklightControlMode, BacklightState, percentage_to_level,
};
use crate::features::battery::{BatteryCapabilities, BatteryStatus, UnifiedBattery};
use crate::features::brightness_control::{
    brightness_to_percent, percent_to_brightness, BrightnessControl, BrightnessInfo,
};
use crate::features::color_led::{ColorLedEffects, LedInfo};
use crate::features::device_information::DeviceInfo;
use crate::features::device_name::{DeviceName, DeviceType};
use crate::features::dpi::{AdjustableDpi, SensorDpi};
use crate::features::extended_dpi::{DpiSensorCaps, ExtendedAdjustableDpi, SensorDpiWrite};
use crate::features::fw_version::{DeviceFwVersion, FirmwareInfo};
use crate::features::g_keys::{GKey, GKeyCapabilities};
use crate::features::game_mode::{GameMode, GameModeState};
use crate::features::hi_res_wheel::{HiResWheel, HiResWheelCapabilities, HiResWheelMode};
use crate::features::m_keys::{MKey, MKeyCapabilities};
use crate::features::onboard::{OnboardProfiles, PROFILE_DIRECTORY_SECTOR, ProfilesDesc};
use crate::features::per_key_illumination::PerKeyIllumination;
use crate::features::per_key_legacy::PerKeyLegacy;
use crate::features::report_rate::{ConnectionType, ExtendedReportRate, ReportRate};
use crate::features::reprog_controls::{
    ControlRow, ReportingState, ReportingChange, ReportingChangeEcho, ControlNumber, ReprogControls,
};
use crate::features::rgb_effects::{
    RgbClusterInfo, RgbEffectInfo, RgbEffects, RgbEffectsInfo, RgbPowerMode, RgbPowerModeConfig,
};
use crate::features::smart_shift::{SmartShift, SmartShiftEnhanced, SmartShiftState};
use crate::profiles;
use crate::transport::Transport;

/// A discovered HID++ device bound to a transport.
pub struct HidppDevice<T: Transport> {
    client: HidppClient<T>,
}

impl<T: Transport> HidppDevice<T> {
    /// Creates a device and performs IFeatureSet feature discovery.
    pub fn open(transport: T, device_index: u8) -> Result<Self, HidppError> {
        let mut client = HidppClient::new(transport, device_index);
        client.discover_features()?;
        Ok(Self { client })
    }

    pub fn client(&self) -> &HidppClient<T> {
        &self.client
    }

    pub fn client_mut(&mut self) -> &mut HidppClient<T> {
        &mut self.client
    }

    pub fn features(&self) -> &FeatureTable {
        self.client.features()
    }

    /// `true` when `feature_id` was advertised by the device's feature table.
    pub fn has_feature(&self, feature_id: u16) -> bool {
        self.client.features().contains(feature_id)
    }

    pub fn firmware(&mut self) -> Result<Vec<FirmwareInfo>, HidppError> {
        DeviceFwVersion::all_firmware_info(&mut self.client)
    }

    pub fn name(&mut self) -> Result<String, HidppError> {
        DeviceName::name(&mut self.client)
    }

    pub fn device_type(&mut self) -> Result<DeviceType, HidppError> {
        DeviceName::device_type(&mut self.client)
    }

    /// Reads the four-byte device unit ID (`0x0003`), or `None` when the
    /// device does not expose DeviceInformation.
    pub fn unit_id(&mut self) -> Result<Option<[u8; 4]>, HidppError> {
        DeviceInfo::unit_id(&mut self.client)
    }

    pub fn battery_capabilities(&mut self) -> Result<BatteryCapabilities, HidppError> {
        UnifiedBattery::capabilities(&mut self.client)
    }

    pub fn battery_status(&mut self) -> Result<BatteryStatus, HidppError> {
        UnifiedBattery::status(&mut self.client)
    }

    /// `true` when the device exposes either DPI feature (`0x2201` or `0x2202`).
    pub fn has_dpi(&self) -> bool {
        self.has_feature(AdjustableDpi::FEATURE_ID)
            || self.has_feature(ExtendedAdjustableDpi::FEATURE_ID)
    }

    /// Number of adjustable sensors reported by the DPI feature.
    pub fn dpi_sensor_count(&mut self) -> Result<u8, HidppError> {
        if self.has_feature(AdjustableDpi::FEATURE_ID) {
            AdjustableDpi::sensor_count(&mut self.client)
        } else if self.has_feature(ExtendedAdjustableDpi::FEATURE_ID) {
            ExtendedAdjustableDpi::count(&mut self.client)
        } else {
            Err(HidppError::UnsupportedFeature(AdjustableDpi::FEATURE_ID))
        }
    }

    pub fn dpi_list(&mut self, sensor: u8) -> Result<Vec<u16>, HidppError> {
        if self.has_feature(AdjustableDpi::FEATURE_ID) {
            AdjustableDpi::sensor_dpi_list(&mut self.client, sensor)
        } else if self.has_feature(ExtendedAdjustableDpi::FEATURE_ID) {
            ExtendedAdjustableDpi::supported_values(&mut self.client, sensor)
        } else {
            Err(HidppError::UnsupportedFeature(AdjustableDpi::FEATURE_ID))
        }
    }

    /// Reads the current sensor DPI and, when the protocol/firmware reports
    /// one, the sensor's default DPI.
    ///
    /// `0x2201` only carries the default field from feature version 1 and
    /// treats zero as "no default"; `0x2202` does not report a default when
    /// its default-X field is zero. Both map to `SensorDpi::default = None`.
    pub fn sensor_dpi(&mut self, sensor: u8) -> Result<SensorDpi, HidppError> {
        if self.has_feature(AdjustableDpi::FEATURE_ID) {
            return AdjustableDpi::sensor_dpi(&mut self.client, sensor);
        }
        if self.has_feature(ExtendedAdjustableDpi::FEATURE_ID) {
            let reading = ExtendedAdjustableDpi::parameters(&mut self.client, sensor)?;
            return Ok(SensorDpi {
                sensor: reading.sensor,
                current: reading.dpi_x,
                default: match reading.default_dpi_x {
                    0 => None,
                    value => Some(value),
                },
            });
        }
        Err(HidppError::UnsupportedFeature(AdjustableDpi::FEATURE_ID))
    }

    /// Sets sensor DPI through whichever DPI feature the device exposes.
    ///
    /// `0x2202` writes X, Y and lift-off distance in one packet, so the sensor
    /// capability bits decide which fields are populated: Y is locked to X when
    /// the sensor reports an independent Y axis and sent as zero otherwise, and
    /// the current lift-off distance is preserved.
    pub fn set_dpi(&mut self, sensor: u8, dpi: u16) -> Result<(), HidppError> {
        if self.has_feature(AdjustableDpi::FEATURE_ID) {
            return AdjustableDpi::set_sensor_dpi(&mut self.client, sensor, dpi);
        }
        if self.has_feature(ExtendedAdjustableDpi::FEATURE_ID) {
            let caps = ExtendedAdjustableDpi::capabilities(&mut self.client, sensor)?;
            let current = ExtendedAdjustableDpi::parameters(&mut self.client, sensor)?;
            let write = SensorDpiWrite::from_capabilities(&caps, sensor, dpi, dpi, current.lod);
            return ExtendedAdjustableDpi::write_parameters(&mut self.client, &write);
        }
        Err(HidppError::UnsupportedFeature(AdjustableDpi::FEATURE_ID))
    }

    /// Reads the sensor capabilities reported by `0x2202`, if present.
    pub fn extended_dpi_capabilities(
        &mut self,
        sensor: u8,
    ) -> Result<Option<DpiSensorCaps>, HidppError> {
        if !self.has_feature(ExtendedAdjustableDpi::FEATURE_ID) {
            return Ok(None);
        }
        ExtendedAdjustableDpi::capabilities(&mut self.client, sensor).map(Some)
    }

    fn report_rate_connection(&self) -> ConnectionType {
        ConnectionType::from_device_index(self.client.device_index())
    }

    pub fn supported_report_rates(&mut self) -> Result<Vec<PollingRate>, HidppError> {
        if self.has_feature(ExtendedReportRate::FEATURE_ID) {
            return ExtendedReportRate::supported_rates(&mut self.client);
        }
        ReportRate::supported_rates(&mut self.client)
    }

    pub fn report_rate(&mut self) -> Result<PollingRate, HidppError> {
        if self.has_feature(ExtendedReportRate::FEATURE_ID) {
            let connection = self.report_rate_connection();
            return ExtendedReportRate::rate(&mut self.client, connection);
        }
        ReportRate::rate(&mut self.client)
    }

    pub fn set_report_rate(&mut self, rate: PollingRate) -> Result<(), HidppError> {
        if self.has_feature(ExtendedReportRate::FEATURE_ID) {
            let connection = self.report_rate_connection();
            return ExtendedReportRate::set_rate(&mut self.client, connection, rate);
        }
        ReportRate::set_rate(&mut self.client, rate)
    }

    pub fn led_info(&mut self) -> Result<LedInfo, HidppError> {
        ColorLedEffects::get_info(&mut self.client)
    }

    pub fn led_zone_info(&mut self, zone: u8) -> Result<crate::features::ZoneInfo, HidppError> {
        ColorLedEffects::get_zone_info(&mut self.client, zone)
    }

    pub fn led_zone_effect_info(
        &mut self,
        zone: u8,
        effect_index: u8,
    ) -> Result<crate::features::ZoneEffectInfo, HidppError> {
        ColorLedEffects::get_zone_effect_info(&mut self.client, zone, effect_index)
    }

    /// `true` when the device advertises keyboard Backlight2 (0x1982 v3+) with
    /// a software-selectable manual level.
    pub fn has_backlight_control(&mut self) -> bool {
        self.has_feature(Backlight::FEATURE_ID) && Backlight::supports(self.client())
    }

    /// `true` when the device advertises Backlight2 (0x1982) at any version.
    pub fn has_backlight(&self) -> bool {
        self.has_feature(Backlight::FEATURE_ID)
    }

    /// Reads the complete keyboard backlight state (mode, options, timers and
    /// level) from Backlight2 (0x1982). `None` when the feature is absent.
    pub fn keyboard_backlight_state(
        &mut self,
    ) -> Result<Option<BacklightState>, HidppError> {
        if !self.has_backlight() {
            return Ok(None);
        }
        Backlight::read_state(&mut self.client).map(Some)
    }

    /// Reads keyboard backlight brightness as a 0..=100 percentage from
    /// Backlight2 (0x1982). Returns `None` when the feature is absent.
    pub fn keyboard_brightness(&mut self) -> Result<Option<u8>, HidppError> {
        if !self.has_backlight() {
            return Ok(None);
        }
        let info = Backlight::get_info(&mut self.client)?;
        Ok(Some(crate::features::backlight::level_to_percentage(
            info.current_level,
            info.nb_levels,
        )))
    }

    /// Writes keyboard backlight brightness (0..=100 %) through Backlight2
    /// (0x1982): requires feature version 3 and manual-level support, reads the
    /// configuration, selects PermanentManual with the mapped level (enabling
    /// the backlight), writes every other field back as read and verifies the
    /// readback before reporting success.
    pub fn set_keyboard_brightness(&mut self, percent: u8) -> Result<BacklightState, HidppError> {
        if !self.has_backlight() {
            return Err(HidppError::UnsupportedFeature(Backlight::FEATURE_ID));
        }
        let version = Backlight::version(self.client());
        let info = Backlight::get_info(&mut self.client)?;
        let mut config = Backlight::get_config(&mut self.client)?;
        let before = crate::features::backlight::state_from(&config, &info, version);
        if !before.supports_level {
            return Err(HidppError::InvalidData(
                "this keyboard does not expose a software backlight level (0x1982 v3+ with manual mode support required)".into(),
            ));
        }
        let level = percentage_to_level(percent.min(100), info.nb_levels);
        config.enabled = true;
        config.mode = BacklightControlMode::PermanentManual;
        config.current_level = level;
        Backlight::set_config(&mut self.client, &config)?;
        let readback_config = Backlight::get_config(&mut self.client)?;
        let readback_info = Backlight::get_info(&mut self.client)?;
        let after = crate::features::backlight::state_from(&readback_config, &readback_info, version);
        if !after.enabled
            || after.mode != BacklightControlMode::PermanentManual
            || after.current_level != level
        {
            return Err(HidppError::InvalidData(format!(
                "backlight level did not stick after writing: requested level {level}, read back level {} in mode {:?} (enabled {})",
                after.current_level, after.mode, after.enabled
            )));
        }
        Ok(after)
    }

    /// Switches the backlight between automatic (ambient light) and held
    /// manual level, preserving all other configuration fields.
    pub fn set_keyboard_backlight_mode(
        &mut self,
        automatic: bool,
    ) -> Result<BacklightState, HidppError> {
        Backlight::update(&mut self.client, BacklightChange::Automatic(automatic))
    }

    /// Toggles battery power saving on the backlight.
    pub fn set_keyboard_backlight_power_save(
        &mut self,
        enabled: bool,
    ) -> Result<BacklightState, HidppError> {
        Backlight::update(&mut self.client, BacklightChange::PowerSave(enabled))
    }

    /// Sets the backlight fade-out duration in seconds (multiple of 5).
    pub fn set_keyboard_backlight_duration(
        &mut self,
        seconds: u16,
    ) -> Result<BacklightState, HidppError> {
        Backlight::update(&mut self.client, BacklightChange::Duration(seconds))
    }

    /// `true` when the device advertises BrightnessControl (0x8040).
    pub fn has_brightness_control(&self) -> bool {
        self.has_feature(BrightnessControl::FEATURE_ID)
    }

    /// Reads BrightnessControl (0x8040) range/capability information.
    pub fn brightness_control_info(&mut self) -> Result<Option<BrightnessInfo>, HidppError> {
        if !self.has_brightness_control() {
            return Ok(None);
        }
        BrightnessControl::get_info(&mut self.client).map(Some)
    }

    /// Reads hardware brightness as a 0..=100 percentage; `None` when 0x8040
    /// is absent.
    pub fn hardware_brightness(&mut self) -> Result<Option<u8>, HidppError> {
        if !self.has_brightness_control() {
            return Ok(None);
        }
        let info = BrightnessControl::get_info(&mut self.client)?;
        if !info.has_range() {
            return Ok(Some(0));
        }
        let value = BrightnessControl::get_brightness(&mut self.client)?;
        Ok(Some(brightness_to_percent(
            value,
            info.min_brightness,
            info.max_brightness,
        )))
    }

    /// Writes hardware brightness as a 0..=100 percentage through 0x8040 and
    /// verifies the readback, returning the percentage the device now reports.
    pub fn set_brightness_percent(&mut self, percent: u8) -> Result<u8, HidppError> {
        if !self.has_brightness_control() {
            return Err(HidppError::UnsupportedFeature(
                BrightnessControl::FEATURE_ID,
            ));
        }
        let info = BrightnessControl::get_info(&mut self.client)?;
        if !info.has_range() {
            return Err(HidppError::InvalidData(
                "BrightnessControl reported an empty brightness range".into(),
            ));
        }
        let target = percent_to_brightness(percent.min(100), info.min_brightness, info.max_brightness);
        BrightnessControl::set_brightness(&mut self.client, target)?;
        let readback = BrightnessControl::get_brightness(&mut self.client)?;
        if readback != target {
            return Err(HidppError::InvalidData(format!(
                "brightness did not stick after writing: wrote {target}, read back {readback}"
            )));
        }
        Ok(brightness_to_percent(
            readback,
            info.min_brightness,
            info.max_brightness,
        ))
    }

    /// Reads the illumination state exposed by 0x8040.
    pub fn illumination(&mut self) -> Result<bool, HidppError> {
        BrightnessControl::get_illumination(&mut self.client)
    }

    /// Enables or disables illumination exposed by 0x8040.
    pub fn set_illumination(&mut self, enabled: bool) -> Result<(), HidppError> {
        BrightnessControl::set_illumination(&mut self.client, enabled)
    }

    /// Reads the 0x8071 power-mode configuration.
    pub fn rgb_power_mode_config(&mut self) -> Result<RgbPowerModeConfig, HidppError> {
        RgbEffects::get_power_mode_config(&mut self.client)
    }

    /// Writes the 0x8071 power-mode configuration.
    pub fn set_rgb_power_mode_config(
        &mut self,
        config: &RgbPowerModeConfig,
    ) -> Result<(), HidppError> {
        RgbEffects::set_power_mode_config(&mut self.client, config)
    }

    /// Reads the current 0x8071 power mode.
    pub fn rgb_power_mode(&mut self) -> Result<RgbPowerMode, HidppError> {
        RgbEffects::get_power_mode(&mut self.client)
    }

    /// Sets the 0x8071 power mode (requires `SW_CONTROL_POWER_MODES` control).
    pub fn set_rgb_power_mode(&mut self, mode: RgbPowerMode) -> Result<(), HidppError> {
        RgbEffects::set_power_mode(&mut self.client, mode)
    }

    /// Sends the 0x8071 shutdown command when the device advertises it.
    pub fn rgb_shutdown(&mut self) -> Result<(), HidppError> {
        RgbEffects::shutdown(&mut self.client)
    }

    /// Reads Game Mode state via feature 0x4522.
    pub fn game_mode(&mut self) -> Result<GameModeState, HidppError> {
        GameMode::get(&mut self.client)
    }

    /// Writes Game Mode state via feature 0x4522.
    pub fn set_game_mode(&mut self, enabled: bool) -> Result<(), HidppError> {
        GameMode::set(&mut self.client, enabled)
    }

    /// Reads the G-key count/flags via feature 0x8010.
    pub fn g_key_capabilities(&mut self) -> Result<GKeyCapabilities, HidppError> {
        GKey::capabilities(&mut self.client)
    }

    /// Reads one G-key state (0-based index).
    pub fn g_key_state(&mut self, key: u8) -> Result<bool, HidppError> {
        GKey::key_state(&mut self.client, key)
    }

    /// Writes one G-key state (0-based index).
    pub fn set_g_key_state(&mut self, key: u8, pressed: bool) -> Result<(), HidppError> {
        GKey::set_key_state(&mut self.client, key, pressed)
    }

    /// Reads the M-key count/flags via feature 0x8020.
    pub fn m_key_capabilities(&mut self) -> Result<MKeyCapabilities, HidppError> {
        MKey::capabilities(&mut self.client)
    }

    /// Reads one M-key state (0-based index).
    pub fn m_key_state(&mut self, key: u8) -> Result<bool, HidppError> {
        MKey::key_state(&mut self.client, key)
    }

    /// Writes one M-key state (0-based index).
    pub fn set_m_key_state(&mut self, key: u8, pressed: bool) -> Result<(), HidppError> {
        MKey::set_key_state(&mut self.client, key, pressed)
    }

    /// Writes one per-key RGB zone and commits the frame. Uses 0x8081 when
    /// advertised, falling back to the legacy 0x8080 whole-keyboard stream.
    pub fn set_per_key_color(&mut self, zone: u8, r: u8, g: u8, b: u8) -> Result<(), HidppError> {
        if self.has_feature(PerKeyIllumination::FEATURE_ID) {
            PerKeyIllumination::set_color(&mut self.client, zone, r, g, b)
        } else if self.has_feature(PerKeyLegacy::FEATURE_ID) {
            PerKeyLegacy::set_all_keys_color(&mut self.client, lxhub_core::RgbColor::new(r, g, b))
        } else {
            Err(HidppError::UnsupportedFeature(PerKeyIllumination::FEATURE_ID))
        }
    }

    /// Present per-key zone IDs reported by every `0x8081` presence page.
    pub fn per_key_present_zones(&mut self) -> Result<Vec<u8>, HidppError> {
        PerKeyIllumination::present_zones(&mut self.client)
    }

    /// Sets the same colour on an explicit list of `0x8081` zones (chunked to
    /// 13 IDs per request) and commits the frame.
    pub fn set_per_key_zones_color(
        &mut self,
        zones: &[u8],
        color: lxhub_core::RgbColor,
    ) -> Result<(), HidppError> {
        PerKeyIllumination::set_zones_single_color(&mut self.client, color, zones)
    }

    pub fn rgb_effects_info(&mut self) -> Result<RgbEffectsInfo, HidppError> {
        RgbEffects::get_info(&mut self.client)
    }

    /// Number of RGB lighting clusters advertised by feature 0x8071.
    pub fn rgb_zone_count(&mut self) -> Result<u8, HidppError> {
        RgbEffects::get_info(&mut self.client).map(|info| info.cluster_count)
    }

    pub fn rgb_cluster_info(&mut self, cluster: u8) -> Result<RgbClusterInfo, HidppError> {
        RgbEffects::get_cluster_info(&mut self.client, cluster)
    }

    pub fn rgb_effect_info(
        &mut self,
        cluster: u8,
        effect_index: u8,
    ) -> Result<RgbEffectInfo, HidppError> {
        RgbEffects::get_effect_info(&mut self.client, cluster, effect_index)
    }

    /// Enumerates the device's RGB zones and each zone's advertised effects.
    /// Returns `None` when the device exposes neither 0x8070 nor 0x8071.
    pub fn lighting_info(&mut self) -> Result<Option<crate::lighting::LightingInfo>, HidppError> {
        crate::lighting::discover_lighting(&mut self.client)
    }

    /// Applies one lighting effect using a previously discovered layout. Frames
    /// are only sent to zones/effects the device actually advertises.
    pub fn apply_lighting_zone(
        &mut self,
        info: &crate::lighting::LightingInfo,
        lease: &mut Option<crate::lighting::RgbControlLease>,
        zone: u8,
        effect: &LightingEffect,
    ) -> Result<u16, HidppError> {
        crate::lighting::apply_zone_effect(&mut self.client, info, lease, zone, effect)
    }

    /// Returns RGB cluster software control to the firmware.
    pub fn release_lighting_control(
        &mut self,
        lease: &mut Option<crate::lighting::RgbControlLease>,
    ) -> Result<(), HidppError> {
        crate::lighting::release_rgb_control(&mut self.client, lease)
    }

    /// Reads SmartShift mode/threshold, preferring feature 0x2111 when present.
    pub fn smart_shift(&mut self) -> Result<SmartShiftState, HidppError> {
        let enhanced = self.has_feature(SmartShiftEnhanced::FEATURE_ID);
        if enhanced {
            SmartShiftEnhanced::get(&mut self.client)
        } else {
            SmartShift::get(&mut self.client)
        }
    }

    /// Writes SmartShift mode/threshold, preferring feature 0x2111 when present.
    pub fn set_smart_shift(&mut self, state: SmartShiftState) -> Result<(), HidppError> {
        let enhanced = self.has_feature(SmartShiftEnhanced::FEATURE_ID);
        if enhanced {
            SmartShiftEnhanced::set(&mut self.client, state)
        } else {
            SmartShift::set(&mut self.client, state)
        }
    }

    pub fn hi_res_wheel_capabilities(&mut self) -> Result<HiResWheelCapabilities, HidppError> {
        HiResWheel::capabilities(&mut self.client)
    }

    pub fn hi_res_wheel_mode(&mut self) -> Result<HiResWheelMode, HidppError> {
        HiResWheel::mode(&mut self.client)
    }

    pub fn set_hi_res_wheel_mode(&mut self, mode: HiResWheelMode) -> Result<(), HidppError> {
        HiResWheel::set_mode(&mut self.client, mode)
    }

    pub fn hi_res_wheel_ratcheted(&mut self) -> Result<bool, HidppError> {
        HiResWheel::ratchet(&mut self.client)
    }

    pub fn profiles_desc(&mut self) -> Result<ProfilesDesc, HidppError> {
        OnboardProfiles::get_desc(&mut self.client)
    }

    /// Enumerates the ReprogControlsV4 (0x1b04) control table, or returns an
    /// empty list when the device does not advertise the feature.
    ///
    /// G-series mice such as the G502 X family keep their button map in
    /// onboard profile flash and do not expose 0x1b04 at all.
    pub fn reprog_controls(&mut self) -> Result<Vec<ControlRow>, HidppError> {
        if !self.has_feature(ReprogControls::FEATURE_ID) {
            return Ok(Vec::new());
        }
        ReprogControls::list_controls(&mut self.client)
    }

    /// Reads the reporting/remapping state of one 0x1b04 control.
    pub fn reprog_control_reporting(&mut self, cid: ControlNumber) -> Result<ReportingState, HidppError> {
        ReprogControls::get_cid_reporting(&mut self.client, cid)
    }

    /// Applies a `setCidReporting` change to one 0x1b04 control.
    pub fn set_reprog_control_reporting(
        &mut self,
        cid: ControlNumber,
        change: ReportingChange,
    ) -> Result<ReportingChangeEcho, HidppError> {
        ReprogControls::set_cid_reporting(&mut self.client, cid, change)
    }

    /// Reads and decodes one onboard profile sector using `format` (1 to 7).
    ///
    /// Sector `0x0000` holds the profile directory, so it is rejected here.
    pub fn read_profile(
        &mut self,
        format: u8,
        sector: u16,
        sector_size: u16,
    ) -> Result<Profile, HidppError> {
        self.read_profile_checked(format, sector, sector_size, true)
    }

    /// Reads one onboard profile sector, optionally skipping CRC verification.
    ///
    /// Factory (ROM) profile sectors on some models have no CRC, so read-only
    /// factory fallbacks pass `require_crc = false`.
    pub fn read_profile_checked(
        &mut self,
        format: u8,
        sector: u16,
        sector_size: u16,
        require_crc: bool,
    ) -> Result<Profile, HidppError> {
        if sector == PROFILE_DIRECTORY_SECTOR {
            return Err(HidppError::InvalidData(
                "sector 0x0000 holds the onboard profile directory, not a profile".into(),
            ));
        }
        let raw = OnboardProfiles::read_sector(&mut self.client, sector, sector_size)?;
        profiles::decode_profile_checked(format, &raw, require_crc)
    }

    /// Encodes `profile` for `format` and writes it to `sector`.
    ///
    /// Sector `0x0000` holds the onboard profile directory, so it is rejected here.
    pub fn write_profile(
        &mut self,
        format: u8,
        sector: u16,
        sector_size: u16,
        profile: &Profile,
    ) -> Result<(), HidppError> {
        if sector == PROFILE_DIRECTORY_SECTOR {
            return Err(HidppError::InvalidData(
                "sector 0x0000 holds the onboard profile directory, not a profile".into(),
            ));
        }
        let raw = profiles::encode_profile(format, profile, sector_size)?;
        OnboardProfiles::write_sector(&mut self.client, sector, &raw)
    }
}
//! High-level device facade combining feature discovery and feature handlers.

use lxhub_core::{LightingEffect, PollingRate, Profile};

use crate::client::{FeatureTable, HidppClient};
use crate::error::HidppError;
use crate::features::battery::{BatteryCapabilities, BatteryStatus, UnifiedBattery};
use crate::features::color_led::{ColorLedEffects, LedInfo};
use crate::features::device_name::{DeviceName, DeviceType};
use crate::features::dpi::{AdjustableDpi, SensorDpi};
use crate::features::fw_version::{DeviceFwVersion, FirmwareInfo};
use crate::features::onboard::{OnboardProfiles, PROFILE_DIRECTORY_SECTOR, ProfilesDesc};
use crate::features::report_rate::ReportRate;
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

    pub fn battery_capabilities(&mut self) -> Result<BatteryCapabilities, HidppError> {
        UnifiedBattery::capabilities(&mut self.client)
    }

    pub fn battery_status(&mut self) -> Result<BatteryStatus, HidppError> {
        UnifiedBattery::status(&mut self.client)
    }

    pub fn dpi_list(&mut self, sensor: u8) -> Result<Vec<u16>, HidppError> {
        AdjustableDpi::sensor_dpi_list(&mut self.client, sensor)
    }

    pub fn sensor_dpi(&mut self, sensor: u8) -> Result<SensorDpi, HidppError> {
        AdjustableDpi::sensor_dpi(&mut self.client, sensor)
    }

    pub fn set_dpi(&mut self, sensor: u8, dpi: u16) -> Result<(), HidppError> {
        AdjustableDpi::set_sensor_dpi(&mut self.client, sensor, dpi)
    }

    pub fn report_rate(&mut self) -> Result<PollingRate, HidppError> {
        ReportRate::rate(&mut self.client)
    }

    pub fn set_report_rate(&mut self, rate: PollingRate) -> Result<(), HidppError> {
        ReportRate::set_rate(&mut self.client, rate)
    }

    pub fn led_info(&mut self) -> Result<LedInfo, HidppError> {
        ColorLedEffects::get_info(&mut self.client)
    }

    pub fn set_zone_effect(
        &mut self,
        zone: u8,
        effect: &LightingEffect,
        persist: bool,
    ) -> Result<(), HidppError> {
        ColorLedEffects::set_zone_effect(&mut self.client, zone, effect, persist)
    }

    pub fn profiles_desc(&mut self) -> Result<ProfilesDesc, HidppError> {
        OnboardProfiles::get_desc(&mut self.client)
    }

    /// Reads and decodes one onboard profile sector using `format` (2, 3, or 4).
    ///
    /// Sector `0x0000` holds the profile directory, so it is rejected here.
    pub fn read_profile(
        &mut self,
        format: u8,
        sector: u16,
        sector_size: u16,
    ) -> Result<Profile, HidppError> {
        if sector == PROFILE_DIRECTORY_SECTOR {
            return Err(HidppError::InvalidData(
                "sector 0x0000 holds the onboard profile directory, not a profile".into(),
            ));
        }
        let raw = OnboardProfiles::read_sector(&mut self.client, sector, sector_size)?;
        profiles::decode_profile(format, &raw)
    }

    /// Encodes `profile` for `format` and writes it to `sector`.
    ///
    /// Sector `0x0000` holds the profile directory, so it is rejected here.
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

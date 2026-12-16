//! Raw HID++ audio feature handlers for Logitech headsets.
//!
//! Logitech audio devices expose a fixed feature table, so the public probes
//! address raw feature-table indices instead of resolving feature IDs through
//! IRoot. The index/function pairs below follow the documented device
//! behaviour for each headset family (public HeadsetControl device notes):
//!
//! - G PRO family (0x0aa7, 0x0aaa, 0x0aba, 0x0afb, 0x0afc): battery at
//!   feature 6 fn 0, sidetone at feature 5 fn 1, inactive time at feature 7 fn 2.
//! - G633/G635/G733/G933/G935 family (0x0a5c, 0x0a89, 0x0a5b, 0x0a87, 0x0ab5,
//!   0x0afe, 0x0b1f): battery at feature 8 fn 0, sidetone at feature 7 fn 1.
//! - G535 (0x0ac4): battery at feature 5 fn 0, sidetone at feature 4 fn 1,
//!   inactive time at feature 5 fn 2 with a discrete minute set.
//!
//! The G PRO X 2 (0x0af7) uses the 64-byte Centurion bridge protocol (report
//! `0x51`) instead of HID++ 2.0 long reports, so it is intentionally absent
//! here; its audio controls fall back to the PipeWire mixer.

use lxhub_hidpp::{HidppClient, Transport};

use crate::AudioError;

/// A raw `(feature_index, function_id)` request target.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FeatureRef {
    pub index: u8,
    pub function: u8,
}

impl FeatureRef {
    pub const fn new(index: u8, function: u8) -> Self {
        Self { index, function }
    }
}

/// Feature targets of one headset family. Absent controls are `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioHidppProfile {
    pub battery: Option<FeatureRef>,
    pub sidetone: Option<FeatureRef>,
    pub inactive_time: Option<FeatureRef>,
}

/// Maximum sidetone level accepted by the headsets (device scale 0..=100).
pub const SIDETONE_MAX: u8 = 100;
/// Maximum inactive-time value for families with a free minute range.
pub const INACTIVE_TIME_MAX: u8 = 90;

/// Discrete inactive-time minutes accepted by the G535.
const G535_INACTIVE_STEPS: [u8; 7] = [0, 1, 2, 5, 10, 15, 30];

/// Resolves the audio HID++ profile for a known Logitech headset PID.
pub fn profile_for_pid(pid: u16) -> Option<AudioHidppProfile> {
    match pid {
        // G PRO / G PRO X family.
        0x0aa7 | 0x0aaa | 0x0aba | 0x0afb | 0x0afc => Some(AudioHidppProfile {
            battery: Some(FeatureRef::new(6, 0)),
            sidetone: Some(FeatureRef::new(5, 1)),
            inactive_time: Some(FeatureRef::new(7, 2)),
        }),
        // G633 / G635 / G733 / G933 / G935 family.
        0x0a5c | 0x0a89 | 0x0a5b | 0x0a87 | 0x0ab5 | 0x0afe | 0x0b1f => Some(AudioHidppProfile {
            battery: Some(FeatureRef::new(8, 0)),
            sidetone: Some(FeatureRef::new(7, 1)),
            inactive_time: None,
        }),
        // G535.
        0x0ac4 => Some(AudioHidppProfile {
            battery: Some(FeatureRef::new(5, 0)),
            sidetone: Some(FeatureRef::new(4, 1)),
            inactive_time: Some(FeatureRef::new(5, 2)),
        }),
        _ => None,
    }
}

/// Decoded battery reading from a headset's HID++ battery reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioBattery {
    /// Battery voltage in millivolts (device reports voltage, not percent).
    pub voltage_mv: u16,
    /// Status byte `1`: charging.
    pub charging: bool,
    /// Status byte `2`: fully charged.
    pub full: bool,
}

/// Reads the headset voltage/charging reply over HID++.
pub fn read_battery<T: Transport>(
    client: &mut HidppClient<T>,
    profile: &AudioHidppProfile,
) -> Result<AudioBattery, AudioError> {
    let feature = profile
        .battery
        .ok_or_else(|| AudioError::Unsupported("battery".to_string()))?;
    let reply = client.request(feature.index, feature.function, &[])?;
    let params = reply.params();
    if params.len() < 3 {
        return Err(AudioError::InvalidValue(
            "battery reply has fewer than 3 parameter bytes".to_string(),
        ));
    }
    let voltage_mv = u16::from_be_bytes([params[0], params[1]]);
    let status = params[2];
    Ok(AudioBattery {
        voltage_mv,
        charging: status == 1,
        full: status == 2,
    })
}

/// Sets the sidetone level (`0..=SIDETONE_MAX`) and returns the clamped value.
pub fn set_sidetone<T: Transport>(
    client: &mut HidppClient<T>,
    profile: &AudioHidppProfile,
    level: u8,
) -> Result<u8, AudioError> {
    let feature = profile
        .sidetone
        .ok_or_else(|| AudioError::Unsupported("sidetone".to_string()))?;
    let level = level.min(SIDETONE_MAX);
    client.request(feature.index, feature.function, &[level])?;
    Ok(level)
}

/// Sets the inactivity auto-sleep timer in minutes and returns the accepted value.
///
/// Values are clamped/stepped per family; the G535 only accepts its discrete
/// step set and echoes the accepted value back for validation.
pub fn set_inactive_time<T: Transport>(
    client: &mut HidppClient<T>,
    pid: u16,
    profile: &AudioHidppProfile,
    minutes: u8,
) -> Result<u8, AudioError> {
    let feature = profile
        .inactive_time
        .ok_or_else(|| AudioError::Unsupported("auto-sleep".to_string()))?;
    let minutes = validate_inactive_time(pid, minutes);
    let reply = client.request(feature.index, feature.function, &[minutes])?;
    if pid == 0x0ac4 {
        if let Some(&echo) = reply.params().first() {
            if echo != minutes {
                return Err(AudioError::InvalidValue(format!(
                    "device rejected inactive time {minutes} (echoed {echo})"
                )));
            }
        }
    }
    Ok(minutes)
}

/// Clamps or snaps an inactive-time value to what `pid` accepts.
pub fn validate_inactive_time(pid: u16, minutes: u8) -> u8 {
    if pid != 0x0ac4 {
        return minutes.min(INACTIVE_TIME_MAX);
    }
    if minutes == 0 {
        return 0;
    }
    G535_INACTIVE_STEPS
        .iter()
        .rev()
        .find(|step| **step != 0 && **step <= minutes)
        .copied()
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_hidpp::{DEVICE_INDEX_DIRECT, MockTransport, Report};

    fn make_client(params: &'static [u8]) -> HidppClient<MockTransport> {
        HidppClient::new(
            MockTransport::new(move |req: &Report| req.reply(params)),
            DEVICE_INDEX_DIRECT,
        )
    }

    #[test]
    fn profiles_match_known_headset_families() {
        let pro = profile_for_pid(0x0aaa).unwrap();
        assert_eq!(pro.battery, Some(FeatureRef::new(6, 0)));
        assert_eq!(pro.sidetone, Some(FeatureRef::new(5, 1)));
        assert_eq!(pro.inactive_time, Some(FeatureRef::new(7, 2)));

        let g733 = profile_for_pid(0x0ab5).unwrap();
        assert_eq!(g733.battery, Some(FeatureRef::new(8, 0)));
        assert_eq!(g733.sidetone, Some(FeatureRef::new(7, 1)));
        assert!(g733.inactive_time.is_none());

        let g535 = profile_for_pid(0x0ac4).unwrap();
        assert_eq!(g535.sidetone, Some(FeatureRef::new(4, 1)));
        assert_eq!(g535.inactive_time, Some(FeatureRef::new(5, 2)));

        // G PRO X 2 uses Centurion and unknown PIDs are unsupported.
        assert!(profile_for_pid(0x0af7).is_none());
        assert!(profile_for_pid(0x1234).is_none());
    }

    #[test]
    fn battery_reply_decodes_voltage_and_status() {
        let profile = profile_for_pid(0x0aaa).unwrap();
        let mut client = make_client(&[0x0e, 0x74, 0x01]);
        let battery = read_battery(&mut client, &profile).unwrap();
        assert_eq!(battery.voltage_mv, 3700);
        assert!(battery.charging);
        assert!(!battery.full);

        let written = client.transport().written();
        assert_eq!(written[0].feature_index, 6);
        assert_eq!(written[0].function_id(), 0);
    }

    #[test]
    fn battery_full_status_is_reported() {
        let profile = profile_for_pid(0x0ab5).unwrap();
        let mut client = make_client(&[0x10, 0x2c, 0x02]);
        let battery = read_battery(&mut client, &profile).unwrap();
        assert_eq!(battery.voltage_mv, 4140);
        assert!(!battery.charging);
        assert!(battery.full);
        assert_eq!(client.transport().written()[0].feature_index, 8);
    }

    #[test]
    fn sidetone_is_clamped_and_sent_on_feature() {
        let profile = profile_for_pid(0x0aaa).unwrap();
        let mut client = make_client(&[0x64]);
        assert_eq!(
            set_sidetone(&mut client, &profile, 200).unwrap(),
            SIDETONE_MAX
        );
        let written = client.transport().written();
        assert_eq!(written[0].feature_index, 5);
        assert_eq!(written[0].function_id(), 1);
        assert_eq!(written[0].params()[0], SIDETONE_MAX);
        assert_eq!(set_sidetone(&mut client, &profile, 30).unwrap(), 30);
    }

    #[test]
    fn sidetone_unsupported_when_profile_lacks_it() {
        let profile = AudioHidppProfile {
            battery: None,
            sidetone: None,
            inactive_time: None,
        };
        let mut client = make_client(&[]);
        assert!(matches!(
            set_sidetone(&mut client, &profile, 10),
            Err(AudioError::Unsupported(_))
        ));
    }

    #[test]
    fn inactive_time_validates_per_family() {
        assert_eq!(validate_inactive_time(0x0ac4, 20), 15);
        assert_eq!(validate_inactive_time(0x0ac4, 100), 30);
        assert_eq!(validate_inactive_time(0x0ac4, 0), 0);
        assert_eq!(validate_inactive_time(0x0aaa, 200), INACTIVE_TIME_MAX);
        assert_eq!(validate_inactive_time(0x0aaa, 30), 30);
    }

    #[test]
    fn inactive_time_round_trips_and_checks_g535_echo() {
        let profile = profile_for_pid(0x0aaa).unwrap();
        let mut client = make_client(&[30]);
        assert_eq!(
            set_inactive_time(&mut client, 0x0aaa, &profile, 30).unwrap(),
            30
        );
        assert_eq!(client.transport().written()[0].feature_index, 7);

        let g535 = profile_for_pid(0x0ac4).unwrap();
        let mut ok = make_client(&[15]);
        assert_eq!(set_inactive_time(&mut ok, 0x0ac4, &g535, 20).unwrap(), 15);

        let mut mismatch = make_client(&[10]);
        assert!(set_inactive_time(&mut mismatch, 0x0ac4, &g535, 20).is_err());
    }
}

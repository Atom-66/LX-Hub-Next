//! The declarative TOML device descriptor and its validation logic.

use lxhub_core::{
    AudioCapabilities, DeviceCapabilities, DeviceCategory, DpiRange, KeyboardCapabilities, PollingRate,
};
use serde::{Deserialize, Serialize};

use crate::DeviceError;

/// How a device is attached when it is matched by a PID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionKind {
    Usb,
    Wireless,
    Receiver,
}

impl ConnectionKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            ConnectionKind::Usb => "usb",
            ConnectionKind::Wireless => "wireless",
            ConnectionKind::Receiver => "receiver",
        }
    }
}

/// Which side of the mouse a callout badge is anchored on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SpotSide {
    Left,
    Right,
}

impl SpotSide {
    pub const fn as_str(self) -> &'static str {
        match self {
            SpotSide::Left => "left",
            SpotSide::Right => "right",
        }
    }
}

/// A per-model button hotspot expressed as a percentage of the product photo.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ButtonSpotDef {
    pub button: u8,
    pub label: String,
    /// Horizontal position, 0..100% from the left edge of the photo.
    pub x: f32,
    /// Vertical position, 0..100% from the top edge of the photo.
    pub y: f32,
    pub side: SpotSide,
    /// Physical outline of the button traced as `[x%, y%]` vertices (0..=100).
    /// Empty falls back to the circular badge only.
    #[serde(default)]
    pub polygon: Vec<[f32; 2]>,
    /// Optional explicit `[x%, y%]` position for the circular badge. Side thumb
    /// buttons use a negative `x` so the leader line anchors in the gutter.
    #[serde(default)]
    pub badge: Option<[f32; 2]>,
}

/// Optional visual presentation metadata for a mouse model.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Visual {
    /// Public product photo URL rendered on the mouse stage.
    pub photo_url: Option<String>,
    /// Per-model hotspot coordinates; empty falls back to the generic layout.
    #[serde(default)]
    pub spots: Vec<ButtonSpotDef>,
}

const DEFAULT_PROFILE_FORMAT: u8 = 4;
const DEFAULT_SECTOR_SIZE: u16 = 255;

/// A device model (mouse, headset, microphone, keyboard) described declaratively
/// in `devices/*.toml` or `devices/audio/*.toml`.
///
/// Mouse-only fields (`button_count`, `onboard_profiles`, `dpi`,
/// `polling_rates`) are optional so audio descriptors can omit them; they take
/// neutral defaults and are only validated for the [`DeviceCategory::Mouse`]
/// category.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceDescriptor {
    pub id: String,
    pub name: String,
    pub vendor_id: u16,
    /// Product category; defaults to [`DeviceCategory::Mouse`] for old descriptors.
    #[serde(default)]
    pub category: DeviceCategory,
    #[serde(default)]
    pub usb_pids: Vec<u16>,
    #[serde(default)]
    pub wireless_pids: Vec<u16>,
    #[serde(default)]
    pub receiver_pids: Vec<u16>,
    /// Number of physical, user-assignable buttons; onboard profile slots may be higher.
    #[serde(default)]
    pub button_count: u8,
    #[serde(default = "default_onboard_profiles")]
    pub onboard_profiles: u8,
    #[serde(default)]
    pub has_gshift: bool,
    #[serde(default)]
    pub has_smartshift: bool,
    #[serde(default)]
    pub dpi: DpiRange,
    #[serde(default)]
    pub polling_rates: Vec<u16>,
    #[serde(default)]
    pub rgb_zones: u8,
    #[serde(default)]
    pub has_battery: bool,
    #[serde(default = "default_profile_format")]
    pub profile_format: u8,
    #[serde(default = "default_sector_size")]
    pub sector_size: u16,
    #[serde(default)]
    pub max_macros: u16,
    #[serde(default)]
    pub visual: Option<Visual>,
    /// Audio-only controls for headsets and microphones.
    #[serde(default)]
    pub audio: Option<AudioCapabilities>,
    /// Keyboard-only controls for gaming keyboards.
    #[serde(default)]
    pub keyboard: Option<KeyboardCapabilities>,
}

/// Backwards-compatible alias for call sites written before multi-category
/// support; a `MouseDescriptor` is just a [`DeviceDescriptor`].
pub type MouseDescriptor = DeviceDescriptor;

fn default_profile_format() -> u8 {
    DEFAULT_PROFILE_FORMAT
}

fn default_sector_size() -> u16 {
    DEFAULT_SECTOR_SIZE
}

fn default_onboard_profiles() -> u8 {
    1
}

impl DeviceDescriptor {
    /// Returns how (or whether) this device matches a `(vendor, product)` pair.
    pub fn matches(&self, vid: u16, pid: u16) -> Option<ConnectionKind> {
        if vid != self.vendor_id {
            return None;
        }
        if self.usb_pids.contains(&pid) {
            return Some(ConnectionKind::Usb);
        }
        if self.wireless_pids.contains(&pid) {
            return Some(ConnectionKind::Wireless);
        }
        if self.receiver_pids.contains(&pid) {
            return Some(ConnectionKind::Receiver);
        }
        None
    }

    /// Validates the descriptor's invariants.
    ///
    /// Mouse-only invariants (`button_count`, `onboard_profiles`, DPI range,
    /// polling rates) are enforced only for [`DeviceCategory::Mouse`]. Audio
    /// descriptors validate their [`AudioCapabilities`] instead.
    pub fn validate(&self) -> Result<(), DeviceError> {
        self.require(!self.id.is_empty(), "id must not be empty")?;
        self.require(!self.name.is_empty(), "name must not be empty")?;
        self.require(self.vendor_id != 0, "vendor_id must not be 0")?;
        self.require(
            !self.usb_pids.is_empty()
                || !self.wireless_pids.is_empty()
                || !self.receiver_pids.is_empty(),
            "at least one of usb_pids, wireless_pids, or receiver_pids must be non-empty",
        )?;

        for pid in self
            .usb_pids
            .iter()
            .chain(self.wireless_pids.iter())
            .chain(self.receiver_pids.iter())
        {
            self.require(*pid != 0, "PIDs must not be 0")?;
        }

        if self.category == DeviceCategory::Mouse {
            self.validate_mouse_fields()?;
        } else if self.category.is_audio() {
            let audio = self.audio.as_ref().ok_or_else(|| DeviceError::Invalid {
                id: self.id.clone(),
                message: "audio descriptors must define an [audio] section".to_string(),
            })?;
            self.validate_audio_fields(audio)?;
        } else if self.category.is_keyboard() {
            self.require(
                self.keyboard.is_some(),
                "keyboard descriptors must define a [keyboard] section",
            )?;
        }

        if let Some(visual) = &self.visual {
            if let Some(url) = &visual.photo_url {
                self.require(
                    !url.trim().is_empty(),
                    "visual.photo_url must not be empty when set",
                )?;
            }
            for spot in &visual.spots {
                self.require(spot.button > 0, "visual spot button must be greater than 0")?;
                self.require(
                    !spot.label.is_empty(),
                    "visual spot label must not be empty",
                )?;
                self.require(
                    (0.0..=100.0).contains(&spot.x),
                    "visual spot x must be within 0..100",
                )?;
                self.require(
                    (0.0..=100.0).contains(&spot.y),
                    "visual spot y must be within 0..100",
                )?;
                if !spot.polygon.is_empty() {
                    self.require(
                        spot.polygon.len() >= 3,
                        "visual spot polygon must have at least 3 points",
                    )?;
                    for vertex in &spot.polygon {
                        self.require(
                            (0.0..=100.0).contains(&vertex[0])
                                && (0.0..=100.0).contains(&vertex[1]),
                            "visual spot polygon vertices must be within 0..100",
                        )?;
                    }
                }
            }
        }

        Ok(())
    }

    /// Converts this descriptor into resolved [`DeviceCapabilities`].
    pub fn capabilities(&self) -> Result<DeviceCapabilities, DeviceError> {
        let mut polling_rates = Vec::with_capacity(self.polling_rates.len());
        for hz in &self.polling_rates {
            let rate = PollingRate::from_hz(*hz).ok_or_else(|| DeviceError::Invalid {
                id: self.id.clone(),
                message: format!("unsupported polling rate {hz} Hz"),
            })?;
            polling_rates.push(rate);
        }

        Ok(DeviceCapabilities {
            category: self.category,
            dpi: self.dpi,
            polling_rates,
            rgb_zones: self.rgb_zones,
            has_battery: self.has_battery,
            onboard_profiles: self.onboard_profiles,
            button_count: self.button_count,
            has_gshift: self.has_gshift,
            has_smartshift: self.has_smartshift,
            max_macros: self.max_macros,
            audio: self.audio,
            keyboard: self.keyboard,
        })
    }

    /// Validates mouse-only invariants (button count, profile slots, DPI, rate).
    fn validate_mouse_fields(&self) -> Result<(), DeviceError> {
        self.require(self.button_count > 0, "button_count must be greater than 0")?;
        self.require(
            self.onboard_profiles > 0,
            "onboard_profiles must be greater than 0",
        )?;
        self.require(self.dpi.min > 0, "dpi.min must be greater than 0")?;
        self.require(self.dpi.max >= self.dpi.min, "dpi.max must be >= dpi.min")?;
        self.require(self.dpi.step > 0, "dpi.step must be greater than 0")?;
        self.require(
            !self.polling_rates.is_empty(),
            "polling_rates must not be empty",
        )?;
        for hz in &self.polling_rates {
            self.require(
                PollingRate::from_hz(*hz).is_some(),
                &format!("unsupported polling rate {hz} Hz"),
            )?;
        }
        Ok(())
    }

    /// Validates audio-only invariants (equalizer band count bounds).
    fn validate_audio_fields(&self, audio: &AudioCapabilities) -> Result<(), DeviceError> {
        self.require(audio.eq_bands <= 10, "audio.eq_bands must be at most 10")?;
        if audio.has_eq {
            self.require(
                matches!(audio.eq_bands, 5 | 10),
                "audio.eq_bands must be 5 or 10 when has_eq is true",
            )?;
        }
        Ok(())
    }

    fn require(&self, cond: bool, message: &str) -> Result<(), DeviceError> {
        if cond {
            Ok(())
        } else {
            Err(DeviceError::Invalid {
                id: self.id.clone(),
                message: message.to_string(),
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid() -> MouseDescriptor {
        MouseDescriptor {
            id: "test-mouse".to_string(),
            name: "Test Mouse".to_string(),
            vendor_id: 0x046d,
            category: DeviceCategory::Mouse,
            usb_pids: vec![0x1234],
            wireless_pids: vec![],
            receiver_pids: vec![],
            button_count: 11,
            onboard_profiles: 5,
            has_gshift: true,
            has_smartshift: false,
            dpi: DpiRange::new(100, 25600, 50),
            polling_rates: vec![125, 250, 500, 1000],
            rgb_zones: 1,
            has_battery: false,
            profile_format: 4,
            sector_size: 255,
            max_macros: 0,
            visual: None,
            audio: None,
            keyboard: None,
        }
    }

    fn audio_descriptor() -> DeviceDescriptor {
        DeviceDescriptor {
            id: "test-headset".to_string(),
            name: "Test Headset".to_string(),
            vendor_id: 0x046d,
            category: DeviceCategory::Headset,
            usb_pids: vec![0x0aaa],
            wireless_pids: vec![],
            receiver_pids: vec![],
            button_count: 0,
            onboard_profiles: 1,
            has_gshift: false,
            has_smartshift: false,
            dpi: DpiRange::default(),
            polling_rates: vec![],
            rgb_zones: 0,
            has_battery: true,
            profile_format: 4,
            sector_size: 255,
            max_macros: 0,
            visual: None,
            audio: Some(AudioCapabilities {
                has_eq: true,
                eq_bands: 10,
                has_sidetone: true,
                has_mic_gain: true,
                has_mic_mute: true,
                has_auto_sleep: true,
                has_surround: false,
            }),
            keyboard: None,
        }
    }

    fn keyboard_descriptor() -> DeviceDescriptor {
        DeviceDescriptor {
            id: "test-keyboard".to_string(),
            name: "Test Keyboard".to_string(),
            vendor_id: 0x046d,
            category: DeviceCategory::Keyboard,
            usb_pids: vec![0xc33f],
            wireless_pids: vec![],
            receiver_pids: vec![],
            button_count: 0,
            onboard_profiles: 1,
            has_gshift: false,
            has_smartshift: false,
            dpi: DpiRange::default(),
            polling_rates: vec![],
            rgb_zones: 2,
            has_battery: false,
            profile_format: 4,
            sector_size: 255,
            max_macros: 0,
            visual: None,
            audio: None,
            keyboard: Some(KeyboardCapabilities {
                has_per_key_rgb: true,
                has_game_mode: true,
                g_key_count: 5,
                layout: lxhub_core::KeyboardLayout::Full,
            }),
        }
    }

    #[test]
    fn valid_descriptor_passes() {
        assert!(valid().validate().is_ok());
    }

    #[test]
    fn empty_id_fails() {
        let mut d = valid();
        d.id.clear();
        assert!(d.validate().is_err());
    }

    #[test]
    fn no_pids_fails() {
        let mut d = valid();
        d.usb_pids.clear();
        assert!(d.validate().is_err());
    }

    #[test]
    fn zero_pid_fails() {
        let mut d = valid();
        d.usb_pids = vec![0];
        assert!(d.validate().is_err());
    }

    #[test]
    fn bad_dpi_range_fails() {
        let mut d = valid();
        d.dpi = DpiRange::new(1000, 100, 50);
        assert!(d.validate().is_err());

        let mut d = valid();
        d.dpi = DpiRange::new(100, 1000, 0);
        assert!(d.validate().is_err());
    }

    #[test]
    fn unsupported_polling_rate_fails() {
        let mut d = valid();
        d.polling_rates = vec![1000, 333];
        assert!(d.validate().is_err());
    }

    #[test]
    fn visual_spots_validate_when_in_range() {
        let mut d = valid();
        d.visual = Some(Visual {
            photo_url: Some("https://example.test/mouse.png".into()),
            spots: vec![ButtonSpotDef {
                button: 1,
                label: "G1".into(),
                x: 30.0,
                y: 15.0,
                side: SpotSide::Right,
                polygon: Vec::new(),
                badge: None,
            }],
        });
        assert!(d.validate().is_ok());
    }

    #[test]
    fn visual_spot_out_of_range_fails() {
        let mut d = valid();
        d.visual = Some(Visual {
            photo_url: None,
            spots: vec![ButtonSpotDef {
                button: 1,
                label: "G1".into(),
                x: 140.0,
                y: 50.0,
                side: SpotSide::Left,
                polygon: Vec::new(),
                badge: None,
            }],
        });
        assert!(d.validate().is_err());
    }

    #[test]
    fn visual_spot_polygon_and_badge_validate() {
        let mut d = valid();
        d.visual = Some(Visual {
            photo_url: None,
            spots: vec![ButtonSpotDef {
                button: 5,
                label: "G6".into(),
                x: 18.0,
                y: 53.0,
                side: SpotSide::Left,
                polygon: vec![[14.0, 47.0], [19.0, 49.0], [22.0, 58.0], [17.0, 57.0]],
                badge: Some([-12.0, 46.0]),
            }],
        });
        assert!(d.validate().is_ok());
    }

    #[test]
    fn visual_spot_polygon_too_few_points_fails() {
        let mut d = valid();
        d.visual = Some(Visual {
            photo_url: None,
            spots: vec![ButtonSpotDef {
                button: 1,
                label: "G1".into(),
                x: 30.0,
                y: 15.0,
                side: SpotSide::Right,
                polygon: vec![[10.0, 10.0], [20.0, 20.0]],
                badge: None,
            }],
        });
        assert!(d.validate().is_err());
    }

    #[test]
    fn visual_spot_polygon_vertex_out_of_range_fails() {
        let mut d = valid();
        d.visual = Some(Visual {
            photo_url: None,
            spots: vec![ButtonSpotDef {
                button: 1,
                label: "G1".into(),
                x: 30.0,
                y: 15.0,
                side: SpotSide::Right,
                polygon: vec![[10.0, 10.0], [20.0, 20.0], [130.0, 30.0]],
                badge: None,
            }],
        });
        assert!(d.validate().is_err());
    }

    #[test]
    fn smartshift_capability_is_resolved() {
        let mut d = valid();
        d.has_smartshift = true;
        let caps = d.capabilities().unwrap();
        assert!(caps.has_smartshift);
    }

    #[test]
    fn matches_by_connection_kind() {
        let d = valid();
        assert_eq!(d.matches(0x046d, 0x1234), Some(ConnectionKind::Usb));
        assert_eq!(d.matches(0x046d, 0x9999), None);
        assert_eq!(d.matches(0x0001, 0x1234), None);
    }

    #[test]
    fn capabilities_are_resolved() {
        let caps = valid().capabilities().unwrap();
        assert_eq!(caps.dpi, DpiRange::new(100, 25600, 50));
        assert_eq!(caps.polling_rates.len(), 4);
        assert!(caps.supports_rate(PollingRate::Hz1000));
        assert_eq!(caps.rgb_zones, 1);
        assert!(!caps.has_battery);
        assert_eq!(caps.onboard_profiles, 5);
        assert_eq!(caps.button_count, 11);
        assert!(caps.has_gshift);
        assert!(!caps.has_smartshift);
        assert_eq!(caps.category, DeviceCategory::Mouse);
        assert!(caps.audio.is_none());
    }

    #[test]
    fn audio_descriptor_validates_without_mouse_fields() {
        let d = audio_descriptor();
        assert!(d.validate().is_ok());
        let caps = d.capabilities().unwrap();
        assert_eq!(caps.category, DeviceCategory::Headset);
        assert!(caps.supports_audio());
        assert!(caps.has_battery);
        assert_eq!(caps.button_count, 0);
        assert!(caps.polling_rates.is_empty());
        let audio = caps.audio().expect("audio capabilities should resolve");
        assert!(audio.supports_eq());
        assert_eq!(audio.eq_band_count(), 10);
    }

    #[test]
    fn headset_without_audio_section_fails() {
        let mut d = audio_descriptor();
        d.audio = None;
        assert!(d.validate().is_err());
    }

    #[test]
    fn audio_eq_band_count_must_be_supported() {
        let mut d = audio_descriptor();
        d.audio.as_mut().unwrap().eq_bands = 7;
        assert!(d.validate().is_err());

        let mut d = audio_descriptor();
        d.audio.as_mut().unwrap().has_eq = false;
        d.audio.as_mut().unwrap().eq_bands = 0;
        assert!(d.validate().is_ok());
    }

    #[test]
    fn category_defaults_to_mouse_on_deserialization() {
        let toml = r#"
id = "legacy"
name = "Legacy Mouse"
vendor_id = 0x046d
usb_pids = [0x1234]
button_count = 6
onboard_profiles = 1
dpi = { min = 200, max = 8000, step = 50 }
polling_rates = [125, 1000]
"#;
        let parsed: DeviceDescriptor = toml::from_str(toml).unwrap();
        assert_eq!(parsed.category, DeviceCategory::Mouse);
        assert!(parsed.audio.is_none());
        assert!(parsed.visual.is_none());
        assert!(parsed.keyboard.is_none());
    }

    #[test]
    fn keyboard_descriptor_validates_without_mouse_fields() {
        let d = keyboard_descriptor();
        assert!(d.validate().is_ok());
        let caps = d.capabilities().unwrap();
        assert_eq!(caps.category, DeviceCategory::Keyboard);
        assert!(caps.supports_keyboard());
        assert!(caps.polling_rates.is_empty());
        let keyboard = caps.keyboard().expect("keyboard capabilities should resolve");
        assert!(keyboard.has_per_key_rgb);
        assert!(keyboard.supports_game_mode());
        assert_eq!(keyboard.g_key_count, 5);
    }

    #[test]
    fn keyboard_without_keyboard_section_fails() {
        let mut d = keyboard_descriptor();
        d.keyboard = None;
        assert!(d.validate().is_err());
    }

    #[test]
    fn keyboard_layout_parses_from_toml() {
        let toml = r#"
id = "kb"
name = "KB"
vendor_id = 0x046d
category = "keyboard"
usb_pids = [0xc342]

[keyboard]
has_per_key_rgb = true
has_game_mode = true
g_key_count = 0
layout = "tkl"
"#;
        let parsed: DeviceDescriptor = toml::from_str(toml).unwrap();
        assert!(parsed.validate().is_ok());
        let kb = parsed.keyboard.unwrap();
        assert_eq!(kb.layout, lxhub_core::KeyboardLayout::Tkl);
        assert!(kb.has_game_mode);
        assert_eq!(kb.g_key_count, 0);
    }
}

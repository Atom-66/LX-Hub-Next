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

/// A physical, user-assignable button declared by the hardware descriptor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ButtonDef {
    /// 1-based physical button id matching HID++ button reports.
    pub button: u8,
    /// Human-readable physical label (e.g. `"Left Click"`).
    pub label: String,
    /// Which flank of the device the control sits on.
    pub side: SpotSide,
}

/// Verification level of a device's visual asset pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualStatus {
    /// No licensed, verifiable photo is bundled yet. No stand-in artwork is
    /// shown; the UI renders an explicit placeholder instead.
    #[default]
    NeedsAsset,
    /// A licensed real photo is bundled and aligned, but some zone masks or
    /// button hotspots still need verification against hardware.
    Partial,
    /// Photo, RGB zone masks and hotspots were all checked against real
    /// hardware references and the running application.
    Verified,
}

/// What kind of light a zone describes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualZoneKind {
    /// Addressable, colour-controllable RGB zone.
    #[default]
    Rgb,
    /// Monochrome status/indicator LED that HID++ does not expose as RGB.
    Indicator,
}

/// One physical light zone mapped onto the device photo by a mask file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisualZoneDef {
    /// Zero-based HID++ RGB zone index (matches `0..rgb_zones` for verified packs).
    pub zone: u8,
    /// Human-readable physical location, e.g. `"Rear light strip · segment 1"`.
    pub name: String,
    /// Bundled mask URL (alpha = lit area) under `/devices/<id>/` or
    /// `/zone-masks/<id>/` for original masks aligned to a runtime asset.
    pub mask: String,
    /// Light kind; RGB zones match the descriptor's `rgb_zones` order.
    #[serde(default)]
    pub kind: VisualZoneKind,
}

/// Authorship and license provenance of a bundled device photograph.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisualCredit {
    /// Where the photo came from, e.g. `"Wikimedia Commons"`.
    pub source: String,
    /// Original photographer/author.
    pub author: String,
    /// SPDX-style license identifier (validated against an allowlist).
    pub license: String,
    /// Canonical license deed URL.
    #[serde(default)]
    pub license_url: String,
    /// Page URL of the original file.
    pub source_url: String,
    /// Retrieval date (`YYYY-MM-DD`).
    #[serde(default)]
    pub retrieved: String,
    /// Edits performed on the original (crop, background removal, ...).
    #[serde(default)]
    pub modifications: String,
}

fn default_visual_view() -> String {
    "top".to_string()
}

/// Visual asset pack and physical geometry of a device.
///
/// Every supported device declares this section so the UI and validation tests
/// can tell the difference between a verified real-photo asset pack and a
/// device that still needs licensed reference material.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Visual {
    /// Verification level of the asset pack.
    #[serde(default)]
    pub status: VisualStatus,
    /// Bundled real-photo URL (`/devices/<id>/photo.webp`). Never remote.
    #[serde(default)]
    pub photo_url: Option<String>,
    /// Pixel width of the bundled photo.
    #[serde(default)]
    pub photo_width: u32,
    /// Pixel height of the bundled photo.
    #[serde(default)]
    pub photo_height: u32,
    /// Camera viewpoint of the photo (`top`, `three_quarter`, `front`, ...).
    #[serde(default = "default_visual_view")]
    pub view: String,
    /// Authorship and license provenance of the photo.
    #[serde(default)]
    pub credit: Option<VisualCredit>,
    /// Source used to verify the physical lighting zones.
    #[serde(default)]
    pub zones_source: Option<String>,
    /// RGB zone masks in HID++ `rgb_zones` order.
    #[serde(default)]
    pub zones: Vec<VisualZoneDef>,
    /// Per-model hotspot coordinates as percentages of the bundled photo.
    #[serde(default)]
    pub spots: Vec<ButtonSpotDef>,
    /// Optional second render (side/thumb view) used for controls that are
    /// hidden on the primary top/front render. Runtime G HUB asset packs fill
    /// these; static bundled packs may leave them empty.
    #[serde(default)]
    pub side_photo_url: Option<String>,
    #[serde(default)]
    pub side_width: u32,
    #[serde(default)]
    pub side_height: u32,
    #[serde(default)]
    pub side_spots: Vec<ButtonSpotDef>,
    /// Source used to verify button locations and IDs.
    #[serde(default)]
    pub buttons_source: Option<String>,
    /// What is missing while `status = "needs_asset"`.
    #[serde(default)]
    pub reason: Option<String>,
}

/// Licenses accepted for bundled device photographs (redistribution allowed).
pub const ALLOWED_VISUAL_LICENSES: &[&str] = &[
    "CC0-1.0",
    "PUBLIC-DOMAIN",
    "CC-BY-2.0",
    "CC-BY-2.5",
    "CC-BY-3.0",
    "CC-BY-4.0",
    "CC-BY-SA-2.0",
    "CC-BY-SA-2.5",
    "CC-BY-SA-3.0",
    "CC-BY-SA-4.0",
];

impl Default for Visual {
    fn default() -> Self {
        Self {
            status: VisualStatus::NeedsAsset,
            photo_url: None,
            photo_width: 0,
            photo_height: 0,
            view: default_visual_view(),
            credit: None,
            zones_source: None,
            zones: Vec::new(),
            spots: Vec::new(),
            side_photo_url: None,
            side_width: 0,
            side_height: 0,
            side_spots: Vec::new(),
            buttons_source: None,
            reason: None,
        }
    }
}

impl Visual {
    /// Returns true when a bundled photo should be rendered.
    pub fn has_photo(&self) -> bool {
        self.status != VisualStatus::NeedsAsset && self.photo_url.is_some()
    }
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
    /// Physical button inventory (independent of whether a photo is bundled).
    #[serde(default)]
    pub buttons: Vec<ButtonDef>,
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

        if self.category == DeviceCategory::Mouse && self.button_count > 0 {
            let mut seen = std::collections::HashSet::new();
            for button in &self.buttons {
                self.require(
                    button.button >= 1 && button.button <= self.button_count,
                    "button id must be within 1..=button_count",
                )?;
                self.require(
                    seen.insert(button.button),
                    "duplicate button id in physical button inventory",
                )?;
                self.require(
                    !button.label.trim().is_empty(),
                    "button label must not be empty",
                )?;
            }
            if !self.buttons.is_empty() {
                self.require(
                    self.buttons.len() == usize::from(self.button_count),
                    "buttons inventory must cover every physical button",
                )?;
            }
        }

        if let Some(visual) = &self.visual {
            self.validate_visual(visual)?;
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

    /// Validates the visual asset pack declared by a descriptor.
    pub fn validate_visual(&self, visual: &Visual) -> Result<(), DeviceError> {
        match visual.status {
            VisualStatus::NeedsAsset => {
                self.require(
                    visual.photo_url.is_none() && visual.credit.is_none(),
                    "needs_asset visual must not declare a photo or credit",
                )?;
                self.require(
                    visual.zones.is_empty()
                        && visual.spots.is_empty()
                        && visual.side_photo_url.is_none()
                        && visual.side_spots.is_empty(),
                    "needs_asset visual must not declare zone masks or spots",
                )?;
                self.require(
                    visual
                        .reason
                        .as_deref()
                        .map(|reason| !reason.trim().is_empty())
                        .unwrap_or(false),
                    "needs_asset visual must explain the missing material in `reason`",
                )?;
                return Ok(());
            }
            VisualStatus::Partial | VisualStatus::Verified => {}
        }
        let photo = visual
            .photo_url
            .as_deref()
            .ok_or_else(|| DeviceError::Invalid {
                id: self.id.clone(),
                message: "visual with a photo must declare photo_url".into(),
            })?;
        let prefix = format!("/devices/{}/", self.id);
        self.require(
            photo.starts_with(&prefix)
                && !photo.contains("://")
                && (photo.ends_with(".webp") || photo.ends_with(".png")),
            "visual.photo_url must be a bundled local /devices/<id>/ photo",
        )?;
        self.require(
            visual.photo_width > 0 && visual.photo_height > 0,
            "visual photo dimensions must be declared",
        )?;
        self.require(
            !visual.view.trim().is_empty(),
            "visual view must describe the camera angle",
        )?;
        let credit = visual.credit.as_ref().ok_or_else(|| DeviceError::Invalid {
            id: self.id.clone(),
            message: "visual with a photo must declare [visual.credit]".into(),
        })?;
        self.require(
            ALLOWED_VISUAL_LICENSES.contains(&credit.license.as_str()),
            "visual.credit.license must be a redistribution-compatible license",
        )?;
        self.require(
            !credit.author.trim().is_empty()
                && !credit.source.trim().is_empty()
                && credit.source_url.starts_with("https://"),
            "visual credit must name source, author and an https source_url",
        )?;
        self.require(
            visual.zones.len() <= usize::from(self.rgb_zones),
            "visual zones cannot exceed rgb_zones",
        )?;
        let mut seen_zones = std::collections::HashSet::new();
        for zone in &visual.zones {
            self.require(
                zone.zone < self.rgb_zones,
                "visual zone index must be within rgb_zones",
            )?;
            self.require(
                seen_zones.insert(zone.zone),
                "duplicate visual zone index",
            )?;
            self.require(
                !zone.name.trim().is_empty(),
                "visual zone name must not be empty",
            )?;
            let original_mask_prefix = format!("/zone-masks/{}/", self.id);
            self.require(
                (zone.mask.starts_with(&prefix) || zone.mask.starts_with(&original_mask_prefix))
                    && !zone.mask.contains("://")
                    && !zone.mask.contains("..")
                    && (zone.mask.ends_with(".png") || zone.mask.ends_with(".svg")),
                "visual zone mask must be a bundled local /devices/<id>/ or /zone-masks/<id>/ file",
            )?;
        }
        if let Some(side) = visual.side_photo_url.as_deref() {
            self.require(
                side.starts_with(&prefix)
                    && !side.contains("://")
                    && (side.ends_with(".png") || side.ends_with(".webp")),
                "visual.side_photo_url must be a bundled local /devices/<id>/ image",
            )?;
            self.require(
                visual.side_width > 0
                    && visual.side_height > 0
                    && !visual.side_spots.is_empty(),
                "visual side render must declare dimensions and spots",
            )?;
            let mut front_buttons: std::collections::HashSet<u8> =
                visual.spots.iter().map(|spot| spot.button).collect();
            for spot in &visual.side_spots {
                self.require(
                    spot.x >= 0.0
                        && spot.x <= 100.0
                        && spot.y >= 0.0
                        && spot.y <= 100.0,
                    "side spot coordinates must be percentages",
                )?;
                front_buttons.insert(spot.button);
            }
            if self.category == DeviceCategory::Mouse && self.button_count > 0 {
                self.require(
                    front_buttons.len() == usize::from(self.button_count),
                    "front and side spots together must cover every physical button",
                )?;
            }
        } else {
            self.require(
                visual.side_width == 0
                    && visual.side_height == 0
                    && visual.side_spots.is_empty(),
                "visual side metadata requires side_photo_url",
            )?;
            if self.category == DeviceCategory::Mouse && self.button_count > 0 {
                self.require(
                    visual.spots.len() == usize::from(self.button_count),
                    "visual spots must cover every physical button",
                )?;
            }
        }
        if visual.status == VisualStatus::Verified {
            self.require(
                visual.zones.len() == usize::from(self.rgb_zones),
                "verified visual must map every RGB zone",
            )?;
            self.require(
                visual.zones_source.is_some(),
                "verified visual must cite its zone source",
            )?;
            if self.category == DeviceCategory::Mouse && self.button_count > 0 {
                self.require(
                    visual.buttons_source.is_some(),
                    "verified visual must cite its button source",
                )?;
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
            buttons: Vec::new(),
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
            buttons: Vec::new(),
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
            buttons: Vec::new(),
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

    fn sample_credit() -> VisualCredit {
        VisualCredit {
            source: "Wikimedia Commons".into(),
            author: "Example Author".into(),
            license: "CC-BY-SA-4.0".into(),
            license_url: "https://creativecommons.org/licenses/by-sa/4.0/".into(),
            source_url: "https://commons.wikimedia.org/wiki/File:Example.jpg".into(),
            retrieved: "2026-12-22".into(),
            modifications: "cropped, background removed".into(),
        }
    }

    fn sample_spots() -> Vec<ButtonSpotDef> {
        (1..=11)
            .map(|button| ButtonSpotDef {
                button,
                label: format!("Button {button}"),
                x: 20.0 + f32::from(button) * 5.0,
                y: 30.0,
                side: SpotSide::Left,
                polygon: vec![[10.0, 20.0], [30.0, 20.0], [30.0, 40.0], [10.0, 40.0]],
                badge: None,
            })
            .collect()
    }

    fn sample_partial_visual() -> Visual {
        Visual {
            status: VisualStatus::Partial,
            photo_url: Some("/devices/test-mouse/photo.webp".into()),
            photo_width: 900,
            photo_height: 1200,
            view: "top".into(),
            credit: Some(sample_credit()),
            zones: vec![VisualZoneDef {
                zone: 0,
                name: "Logo".into(),
                mask: "/devices/test-mouse/zone-0.svg".into(),
                kind: VisualZoneKind::Rgb,
            }],
            spots: sample_spots(),
            ..Default::default()
        }
    }

    #[test]
    fn needs_asset_visual_requires_reason_and_no_invented_geometry() {
        let mut d = valid();
        d.visual = Some(Visual {
            status: VisualStatus::NeedsAsset,
            ..Default::default()
        });
        assert!(d.validate().is_err(), "reason is mandatory");
        d.visual.as_mut().unwrap().reason = Some("no licensed photo yet".into());
        assert!(d.validate().is_ok());

        let mut with_photo = d.clone();
        with_photo.visual.as_mut().unwrap().photo_url =
            Some("/devices/test-mouse/photo.webp".into());
        assert!(with_photo.validate().is_err());

        let mut with_spots = d.clone();
        with_spots.visual.as_mut().unwrap().spots = sample_spots();
        assert!(with_spots.validate().is_err());
    }

    #[test]
    fn photo_visual_requires_license_and_matching_geometry() {
        let mut d = valid();
        d.visual = Some(sample_partial_visual());
        assert!(d.validate().is_ok());

        // Remote or foreign photos are rejected.
        let mut remote = d.clone();
        remote.visual.as_mut().unwrap().photo_url = Some("https://example.test/mouse.png".into());
        assert!(remote.validate().is_err());

        let mut wrong_id = d.clone();
        wrong_id.visual.as_mut().unwrap().photo_url = Some("/devices/other/photo.webp".into());
        assert!(wrong_id.validate().is_err());

        // Non-redistributable licenses are rejected.
        let mut nc = d.clone();
        nc.visual.as_mut().unwrap().credit.as_mut().unwrap().license = "CC-BY-NC-4.0".into();
        assert!(nc.validate().is_err());

        let mut nd = d.clone();
        nd.visual.as_mut().unwrap().credit.as_mut().unwrap().license = "CC-BY-ND-4.0".into();
        assert!(nd.validate().is_err());

        // Zone masks must be local SVG/PNG files matching rgb_zones.
        let mut wrong_mask = d.clone();
        wrong_mask.visual.as_mut().unwrap().zones[0].mask =
            Some("https://example.test/mask.svg".into()).unwrap();
        assert!(wrong_mask.validate().is_err());

        let mut wrong_count = d.clone();
        wrong_count.visual.as_mut().unwrap().zones[0].zone = 5;
        assert!(wrong_count.validate().is_err());

        // Verified packs must map every RGB zone; partial packs may ship a subset.
        let mut subset = d.clone();
        subset.rgb_zones = 2;
        assert!(subset.validate().is_ok());
        subset.visual.as_mut().unwrap().status = VisualStatus::Verified;
        subset.visual.as_mut().unwrap().zones_source = Some("manual".into());
        subset.visual.as_mut().unwrap().buttons_source = Some("teardown".into());
        assert!(subset.validate().is_err());
        subset.visual.as_mut().unwrap().zones.push(VisualZoneDef {
            zone: 1,
            name: "Strip".into(),
            mask: "/devices/test-mouse/zone-1.svg".into(),
            kind: VisualZoneKind::Rgb,
        });
        assert!(subset.validate().is_ok());

        // Spots must cover every physical button.
        let mut missing_spot = d.clone();
        missing_spot.visual.as_mut().unwrap().spots.pop();
        assert!(missing_spot.validate().is_err());

        // Verified visual needs documented sources for zones and buttons.
        let mut verified = d.clone();
        verified.visual.as_mut().unwrap().status = VisualStatus::Verified;
        assert!(verified.validate().is_err());
        verified.visual.as_mut().unwrap().zones_source = Some("product manual".into());
        verified.visual.as_mut().unwrap().buttons_source = Some("teardown photos".into());
        assert!(verified.validate().is_ok());
    }

    #[test]
    fn spot_coordinates_and_polygons_are_bounded() {
        let mut d = valid();
        d.visual = Some(sample_partial_visual());
        d.visual.as_mut().unwrap().spots[0].x = 120.0;
        assert!(d.validate().is_err());

        let mut d = valid();
        d.visual = Some(sample_partial_visual());
        d.visual.as_mut().unwrap().spots[0].polygon = vec![[10.0, 10.0], [20.0, 20.0]];
        assert!(d.validate().is_err());

        let mut d = valid();
        d.visual = Some(sample_partial_visual());
        d.visual.as_mut().unwrap().spots[0].polygon =
            vec![[10.0, 10.0], [200.0, 10.0], [10.0, 20.0]];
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

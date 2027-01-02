//! Encoding of the 11-byte "internal LED" effect record shared by the
//! ColorLedEffects feature (0x8070) and onboard profile lighting slots.
//!
//! Layout (index 0 = effect mode):
//! - `0x00` off
//! - `0x01` static: bytes 1..4 = R, G, B; byte 4 = effect/ramp
//! - `0x03` cycle: bytes 6..8 = period in ms (big-endian); byte 8 = intensity (0 = 100 %)
//! - `0x04` wave: bytes 7..9 = period in ms (big-endian); byte 10 = direction
//! - `0x0A` breathing: bytes 1..4 = R, G, B; bytes 4..6 = period in ms (big-endian);
//!   byte 6 = waveform; byte 7 = intensity (0 = 100 %)

use lxhub_core::{LightingEffect, RgbColor};

pub const LED_ENCODED_LEN: usize = 11;

pub const MODE_OFF: u8 = 0x00;
pub const MODE_STATIC: u8 = 0x01;
pub const MODE_CYCLE: u8 = 0x03;
pub const MODE_WAVE: u8 = 0x04;
pub const MODE_BREATHING: u8 = 0x0A;

/// HID++ `EffectId` wire values used by `ColorLedEffects` (0x8070) and
/// `RgbEffects` (0x8071). Adapted from OpenLogi's typed effect table.
pub const EFFECT_ID_DISABLED: u16 = 0;
pub const EFFECT_ID_FIXED_COLOR: u16 = 1;
pub const EFFECT_ID_PULSING_BREATHING_LEGACY: u16 = 2;
pub const EFFECT_ID_CYCLING: u16 = 3;
pub const EFFECT_ID_COLOR_WAVE: u16 = 4;
pub const EFFECT_ID_STARLIGHT: u16 = 5;
pub const EFFECT_ID_LIGHT_ON_PRESS: u16 = 6;
pub const EFFECT_ID_AUDIO_VISUALIZER: u16 = 7;
pub const EFFECT_ID_BOOT_UP: u16 = 8;
pub const EFFECT_ID_DEMO_MODE: u16 = 9;
pub const EFFECT_ID_PULSING_BREATHING_WAVEFORM: u16 = 10;
pub const EFFECT_ID_RIPPLE: u16 = 11;

/// Number of effect parameter bytes carried by `setZoneEffect` and
/// `setRgbClusterEffect` (the 11-byte onboard record without its mode byte).
pub const EFFECT_PARAM_COUNT: usize = 10;

/// UI effect kind for an advertised HID++ effect ID (`0..=4`), if the effect is
/// one the lighting UI represents.
pub fn ui_kind_for_effect_id(effect_id: u16) -> Option<u8> {
    match effect_id {
        EFFECT_ID_DISABLED => Some(0),
        EFFECT_ID_FIXED_COLOR => Some(1),
        EFFECT_ID_PULSING_BREATHING_LEGACY | EFFECT_ID_PULSING_BREATHING_WAVEFORM => Some(2),
        EFFECT_ID_CYCLING => Some(3),
        EFFECT_ID_COLOR_WAVE => Some(4),
        _ => None,
    }
}

/// HID++ effect IDs that can realise a domain [`LightingEffect`], in order of
/// preference. Empty when the effect has no known wire representation.
///
/// `Off` has no preference: a device can either advertise `Disabled` (0) or be
/// turned off by writing black to its fixed-colour effect.
pub fn effect_id_candidates(effect: &LightingEffect) -> &'static [u16] {
    match effect {
        LightingEffect::Off => &[EFFECT_ID_DISABLED, EFFECT_ID_FIXED_COLOR],
        LightingEffect::Static(_) => &[EFFECT_ID_FIXED_COLOR],
        LightingEffect::Breathing { .. } => &[
            EFFECT_ID_PULSING_BREATHING_WAVEFORM,
            EFFECT_ID_PULSING_BREATHING_LEGACY,
        ],
        LightingEffect::Cycle { .. } => &[EFFECT_ID_CYCLING],
        LightingEffect::Wave { .. } => &[EFFECT_ID_COLOR_WAVE],
        LightingEffect::Custom(_) => &[EFFECT_ID_FIXED_COLOR],
    }
}

/// Builds the ten effect-specific parameter bytes for `setZoneEffect` /
/// `setRgbClusterEffect`: the 11-byte onboard LED record minus its leading
/// mode byte. `FixedColor` uses `[R, G, B, 0, ...]`.
pub fn effect_params(effect: &LightingEffect) -> [u8; EFFECT_PARAM_COUNT] {
    let record = encode_effect(effect);
    let mut out = [0u8; EFFECT_PARAM_COUNT];
    out.copy_from_slice(&record[1..LED_ENCODED_LEN]);
    out
}

/// Encodes a domain lighting effect into the 11-byte onboard LED record.
///
/// `LightingEffect::Custom` carries a per-LED frame buffer that does not fit
/// this record; it is encoded as a static effect of the first color (or off).
pub fn encode_effect(effect: &LightingEffect) -> [u8; LED_ENCODED_LEN] {
    let mut out = [0u8; LED_ENCODED_LEN];
    match effect {
        LightingEffect::Off => {}
        LightingEffect::Static(color) => {
            out[0] = MODE_STATIC;
            out[1] = color.r;
            out[2] = color.g;
            out[3] = color.b;
        }
        LightingEffect::Breathing { color, period_ms } => {
            out[0] = MODE_BREATHING;
            out[1] = color.r;
            out[2] = color.g;
            out[3] = color.b;
            out[4..6].copy_from_slice(&period_ms.to_be_bytes());
        }
        LightingEffect::Cycle { period_ms } => {
            out[0] = MODE_CYCLE;
            out[6..8].copy_from_slice(&period_ms.to_be_bytes());
        }
        LightingEffect::Wave { period_ms } => {
            out[0] = MODE_WAVE;
            out[7..9].copy_from_slice(&period_ms.to_be_bytes());
        }
        LightingEffect::Custom(colors) => {
            if let Some(color) = colors.first() {
                out[0] = MODE_STATIC;
                out[1] = color.r;
                out[2] = color.g;
                out[3] = color.b;
            }
        }
    }
    out
}

/// Decodes an 11-byte onboard LED record. Returns `None` for unknown modes,
/// including an erased (`0xFF`) slot.
pub fn decode_effect(bytes: &[u8]) -> Option<LightingEffect> {
    if bytes.len() < LED_ENCODED_LEN {
        return None;
    }
    let b = &bytes[..LED_ENCODED_LEN];
    let color = RgbColor::new(b[1], b[2], b[3]);
    match b[0] {
        MODE_OFF => Some(LightingEffect::Off),
        MODE_STATIC => Some(LightingEffect::Static(color)),
        MODE_CYCLE => Some(LightingEffect::Cycle {
            period_ms: u16::from_be_bytes([b[6], b[7]]),
        }),
        MODE_WAVE => Some(LightingEffect::Wave {
            period_ms: u16::from_be_bytes([b[7], b[8]]),
        }),
        MODE_BREATHING => Some(LightingEffect::Breathing {
            color,
            period_ms: u16::from_be_bytes([b[4], b[5]]),
        }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_representable_effects() {
        let cases = [
            LightingEffect::Off,
            LightingEffect::Static(RgbColor::new(34, 211, 238)),
            LightingEffect::Breathing {
                color: RgbColor::new(1, 2, 3),
                period_ms: 4000,
            },
            LightingEffect::Cycle { period_ms: 5000 },
            LightingEffect::Wave { period_ms: 3000 },
        ];
        for effect in cases {
            let encoded = encode_effect(&effect);
            assert_eq!(decode_effect(&encoded), Some(effect));
        }
    }

    #[test]
    fn layout_offsets_match_protocol() {
        let static_led = encode_effect(&LightingEffect::Static(RgbColor::new(0x11, 0x22, 0x33)));
        assert_eq!(&static_led[..4], &[MODE_STATIC, 0x11, 0x22, 0x33]);

        let cycle = encode_effect(&LightingEffect::Cycle { period_ms: 0x1234 });
        assert_eq!(cycle[0], MODE_CYCLE);
        assert_eq!(&cycle[6..8], &[0x12, 0x34]);

        let breath = encode_effect(&LightingEffect::Breathing {
            color: RgbColor::WHITE,
            period_ms: 0x0FA0,
        });
        assert_eq!(breath[0], MODE_BREATHING);
        assert_eq!(&breath[4..6], &[0x0F, 0xA0]);

        let wave = encode_effect(&LightingEffect::Wave { period_ms: 0x0BB8 });
        assert_eq!(wave[0], MODE_WAVE);
        assert_eq!(&wave[7..9], &[0x0B, 0xB8]);
    }

    #[test]
    fn effect_params_drop_the_mode_byte() {
        assert_eq!(
            effect_params(&LightingEffect::Static(RgbColor::new(0x11, 0x22, 0x33))),
            [0x11, 0x22, 0x33, 0, 0, 0, 0, 0, 0, 0]
        );
        let breathing = effect_params(&LightingEffect::Breathing {
            color: RgbColor::WHITE,
            period_ms: 0x0FA0,
        });
        assert_eq!(&breathing[..6], &[255, 255, 255, 0x0F, 0xA0, 0]);
        let cycle = effect_params(&LightingEffect::Cycle { period_ms: 0x1234 });
        assert_eq!(&cycle[5..7], &[0x12, 0x34]);
        let wave = effect_params(&LightingEffect::Wave { period_ms: 0x0BB8 });
        assert_eq!(&wave[6..8], &[0x0B, 0xB8]);
    }

    #[test]
    fn effect_id_candidates_cover_every_ui_effect() {
        assert_eq!(effect_id_candidates(&LightingEffect::Off)[0], 0);
        assert_eq!(
            effect_id_candidates(&LightingEffect::Static(RgbColor::WHITE)),
            &[1]
        );
        assert_eq!(
            effect_id_candidates(&LightingEffect::Breathing {
                color: RgbColor::WHITE,
                period_ms: 1000
            }),
            &[10, 2]
        );
        assert_eq!(
            effect_id_candidates(&LightingEffect::Cycle { period_ms: 1000 }),
            &[3]
        );
        assert_eq!(
            effect_id_candidates(&LightingEffect::Wave { period_ms: 1000 }),
            &[4]
        );
        assert_eq!(ui_kind_for_effect_id(10), Some(2));
        assert_eq!(ui_kind_for_effect_id(2), Some(2));
        assert_eq!(ui_kind_for_effect_id(11), None);
    }

    #[test]
    fn unknown_and_erased_modes_decode_to_none() {
        assert_eq!(decode_effect(&[0xFF; LED_ENCODED_LEN]), None);
        assert_eq!(
            decode_effect(&[0; LED_ENCODED_LEN]),
            Some(LightingEffect::Off)
        );
        assert_eq!(decode_effect(&[0x01, 0, 0]), None);
    }

    #[test]
    fn custom_effect_falls_back_to_first_color() {
        let custom = LightingEffect::Custom(vec![RgbColor::new(9, 8, 7), RgbColor::WHITE]);
        assert_eq!(
            decode_effect(&encode_effect(&custom)),
            Some(LightingEffect::Static(RgbColor::new(9, 8, 7)))
        );
        assert_eq!(
            decode_effect(&encode_effect(&LightingEffect::Custom(vec![]))),
            Some(LightingEffect::Off)
        );
    }
}

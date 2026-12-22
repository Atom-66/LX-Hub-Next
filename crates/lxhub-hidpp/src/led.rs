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

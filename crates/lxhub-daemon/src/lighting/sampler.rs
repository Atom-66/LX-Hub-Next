//! Host screen/audio sampling for the `ScreenSample` and `AudioSample` live
//! effects.
//!
//! Real capture is delegated to external PipeWire-friendly tools (e.g.
//! `grim`/`pw-cat`) via [`CommandSampler`]; the analyzers are pure functions
//! and unit-tested.

use std::process::Command;

use lxhub_core::RgbColor;

use super::wave::hsv_to_rgb;
use crate::error::{DaemonError, Result};

/// A single captured frame from a host source.
#[derive(Debug, Clone, PartialEq)]
pub enum SampleFrame {
    /// A raw RGBA8 capture.
    Screen {
        width: u32,
        height: u32,
        rgba: Vec<u8>,
    },
    /// A normalized audio loudness level in `0.0..=1.0`.
    Audio { level: f32 },
}

/// A source of [`SampleFrame`]s.
pub trait Sampler: Send {
    fn capture(&mut self) -> Result<SampleFrame>;
}

/// Returns the representative color for a captured frame.
pub fn dominant_color(frame: &SampleFrame) -> RgbColor {
    match frame {
        SampleFrame::Screen {
            width,
            height,
            rgba,
        } => average_rgb(*width, *height, rgba),
        SampleFrame::Audio { level } => audio_level_color(*level),
    }
}

/// Averages the RGB channels of an RGBA8 buffer, ignoring alpha.
pub fn average_rgb(width: u32, height: u32, rgba: &[u8]) -> RgbColor {
    let pixels = (width as usize)
        .saturating_mul(height as usize)
        .min(rgba.len() / 4);
    if pixels == 0 {
        return RgbColor::BLACK;
    }
    let (mut r, mut g, mut b) = (0u64, 0u64, 0u64);
    for px in rgba.chunks_exact(4).take(pixels) {
        r += px[0] as u64;
        g += px[1] as u64;
        b += px[2] as u64;
    }
    let n = pixels as u64;
    RgbColor::new((r / n) as u8, (g / n) as u8, (b / n) as u8)
}

/// Maps an audio loudness level (`0.0..=1.0`) to a cool-to-hot color.
pub fn audio_level_color(level: f32) -> RgbColor {
    let level = level.clamp(0.0, 1.0);
    let hue = 240.0 * (1.0 - level);
    let value = 0.35 + 0.65 * level;
    hsv_to_rgb(hue, 1.0, value)
}

/// Decodes raw little-endian 16-bit PCM into an RMS loudness level.
pub fn parse_audio_level(pcm: &[u8]) -> f32 {
    let samples = pcm.len() / 2;
    if samples == 0 {
        return 0.0;
    }
    let mut sum = 0.0f64;
    for chunk in pcm.chunks_exact(2).take(samples) {
        let sample = i16::from_le_bytes([chunk[0], chunk[1]]) as f64;
        sum += sample * sample;
    }
    let rms = (sum / samples as f64).sqrt() / 32768.0;
    rms.clamp(0.0, 1.0) as f32
}

/// Which kind of frame a [`CommandSampler`] produces.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SampleKind {
    /// Raw RGBA8 bytes of `width * height * 4` length.
    Screen,
    /// Raw little-endian s16 PCM.
    Audio,
}

/// Captures a frame by spawning an external program and decoding its stdout.
///
/// For screen capture pass a tool emitting raw RGBA (e.g. `grim`); for audio
/// pass a PipeWire recorder emitting raw PCM (e.g. `pw-cat --record --format
/// s16 --rate 48000 --channels 1 -`).
#[derive(Debug, Clone)]
pub struct CommandSampler {
    program: String,
    args: Vec<String>,
    kind: SampleKind,
    width: u32,
    height: u32,
}

impl CommandSampler {
    /// Creates a sampler for raw PCM audio.
    pub fn audio(program: impl Into<String>, args: &[&str]) -> Self {
        Self {
            program: program.into(),
            args: args.iter().map(|s| (*s).to_string()).collect(),
            kind: SampleKind::Audio,
            width: 0,
            height: 0,
        }
    }

    /// Creates a sampler for raw RGBA8 screen frames of `width` x `height`.
    pub fn screen(program: impl Into<String>, args: &[&str], width: u32, height: u32) -> Self {
        Self {
            program: program.into(),
            args: args.iter().map(|s| (*s).to_string()).collect(),
            kind: SampleKind::Screen,
            width,
            height,
        }
    }

    /// Decodes raw stdout bytes into a [`SampleFrame`] according to `kind`.
    pub fn decode(kind: SampleKind, width: u32, height: u32, stdout: &[u8]) -> SampleFrame {
        match kind {
            SampleKind::Screen => SampleFrame::Screen {
                width,
                height,
                rgba: stdout.to_vec(),
            },
            SampleKind::Audio => SampleFrame::Audio {
                level: parse_audio_level(stdout),
            },
        }
    }
}

impl Sampler for CommandSampler {
    fn capture(&mut self) -> Result<SampleFrame> {
        let output = Command::new(&self.program)
            .args(&self.args)
            .output()
            .map_err(|e| DaemonError::Sampler(format!("spawn {}: {e}", self.program)))?;
        if !output.status.success() {
            return Err(DaemonError::Sampler(format!(
                "{} exited with {}",
                self.program, output.status
            )));
        }
        Ok(Self::decode(
            self.kind,
            self.width,
            self.height,
            &output.stdout,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn average_rgb_averages_pixels() {
        let rgba = vec![
            10, 20, 30, 255, 20, 40, 60, 255, 30, 60, 90, 255, 40, 80, 120, 255,
        ];
        assert_eq!(average_rgb(2, 2, &rgba), RgbColor::new(25, 50, 75));
    }

    #[test]
    fn average_rgb_handles_empty_and_truncated() {
        assert_eq!(average_rgb(0, 0, &[]), RgbColor::BLACK);
        assert_eq!(average_rgb(4, 4, &[1, 2, 3, 255]), RgbColor::new(1, 2, 3));
        assert_eq!(average_rgb(1, 1, &[1, 2]), RgbColor::BLACK);
    }

    #[test]
    fn audio_level_color_maps_quiet_to_blue_loud_to_red() {
        let quiet = audio_level_color(0.0);
        let loud = audio_level_color(1.0);
        assert!(quiet.b > quiet.r);
        assert!(loud.r > loud.b);
        assert_eq!(loud, RgbColor::new(255, 0, 0));
    }

    #[test]
    fn parse_audio_level_silence_is_zero() {
        assert_eq!(parse_audio_level(&[0, 0, 0, 0]), 0.0);
        assert_eq!(parse_audio_level(&[]), 0.0);
    }

    #[test]
    fn parse_audio_level_full_scale_is_one() {
        let pcm: Vec<u8> = [0xFF, 0x7F].repeat(8);
        let level = parse_audio_level(&pcm);
        assert!((level - 1.0).abs() < 1e-3, "level was {level}");
    }

    #[test]
    fn decode_produces_screen_and_audio_frames() {
        let screen = CommandSampler::decode(SampleKind::Screen, 2, 1, &[1, 2, 3, 4, 5, 6, 7, 8]);
        assert_eq!(
            screen,
            SampleFrame::Screen {
                width: 2,
                height: 1,
                rgba: vec![1, 2, 3, 4, 5, 6, 7, 8]
            }
        );
        let audio = CommandSampler::decode(SampleKind::Audio, 0, 0, &[0, 0]);
        assert_eq!(audio, SampleFrame::Audio { level: 0.0 });
    }

    #[test]
    fn dominant_color_dispatches_by_frame_kind() {
        let screen = SampleFrame::Screen {
            width: 1,
            height: 1,
            rgba: vec![9, 8, 7, 255],
        };
        assert_eq!(dominant_color(&screen), RgbColor::new(9, 8, 7));
        let audio = SampleFrame::Audio { level: 1.0 };
        assert_eq!(dominant_color(&audio), audio_level_color(1.0));
    }
}

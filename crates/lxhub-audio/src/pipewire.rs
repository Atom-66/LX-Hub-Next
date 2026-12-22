//! PipeWire/PulseAudio node discovery and Logitech identity matching.
//!
//! Nodes are discovered through `pactl --format=json` so matching uses stable
//! node names and device properties rather than localized human output.

use std::collections::HashMap;

use serde::Deserialize;

use crate::AudioError;
use crate::mixer::run_pactl;

/// Direction of a PipeWire audio node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioNodeKind {
    Sink,
    Source,
}

impl AudioNodeKind {
    /// Stable lowercase token used by IPC and selection commands.
    pub const fn as_str(self) -> &'static str {
        match self {
            AudioNodeKind::Sink => "sink",
            AudioNodeKind::Source => "source",
        }
    }

    /// Parses a node kind accepted by the selection IPC command.
    #[allow(clippy::should_implement_trait)] // Option-returning parser kept for existing callers.
    pub fn from_str(value: &str) -> Option<Self> {
        match value {
            "sink" => Some(AudioNodeKind::Sink),
            "source" => Some(AudioNodeKind::Source),
            _ => None,
        }
    }
}

/// One discovered playback sink or capture source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioNode {
    pub name: String,
    pub description: String,
    pub kind: AudioNodeKind,
    /// Numeric pactl sink/source index used for stream rerouting.
    pub index: Option<u32>,
    pub vendor_id: Option<u16>,
    pub product_id: Option<u16>,
    pub volume_percent: Option<u8>,
    pub muted: Option<bool>,
    vendor_candidates: Vec<u16>,
    product_candidates: Vec<u16>,
}

impl AudioNode {
    /// Human-facing label shown in the routing picker.
    pub fn label(&self) -> String {
        if self.description.trim().is_empty() {
            self.name.clone()
        } else {
            format!("{} ({})", self.description.trim(), self.name)
        }
    }
}

/// Device identity used to find the matching Logitech PipeWire nodes.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DeviceIdentity {
    pub vendor_id: Option<u16>,
    pub product_id: Option<u16>,
    pub names: Vec<String>,
    product_ids: Vec<u16>,
}

impl DeviceIdentity {
    /// Builds an identity from the HID descriptor and known device names.
    pub fn new(vendor_id: Option<u16>, product_id: Option<u16>, names: Vec<String>) -> Self {
        let mut product_ids = Vec::new();
        if let Some(id) = product_id {
            product_ids.push(id);
        }
        Self {
            vendor_id,
            product_id,
            names: names
                .into_iter()
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty())
                .collect(),
            product_ids,
        }
    }

    /// Adds USB product ids declared by the model descriptor (for example when
    /// a LIGHTSPEED receiver exposes a different HID product id than the
    /// headset's USB audio device).
    pub fn with_product_ids(mut self, ids: impl IntoIterator<Item = u16>) -> Self {
        for id in ids {
            if id != 0 && !self.product_ids.contains(&id) {
                self.product_ids.push(id);
            }
        }
        self.product_id = self.product_ids.first().copied();
        self
    }

    /// Whether a discovered node belongs to this exact device.
    ///
    /// USB product/vendor ids are authoritative when present (any declared
    /// product id matches). A strong model-name match is only used when the
    /// node exposes no USB ids at all.
    pub fn matches(&self, node: &AudioNode) -> bool {
        let has_node_ids = node.vendor_id.is_some()
            || node.product_id.is_some()
            || !node.vendor_candidates.is_empty()
            || !node.product_candidates.is_empty();
        if has_node_ids {
            let node_vendor_present =
                node.vendor_id.is_some() || !node.vendor_candidates.is_empty();
            let node_product_present =
                node.product_id.is_some() || !node.product_candidates.is_empty();
            let mut matched = false;
            if node_product_present {
                if self.product_ids.is_empty()
                    || !self
                        .product_ids
                        .iter()
                        .any(|expected| node_has_id(node, false, *expected))
                {
                    return false;
                }
                matched = true;
            } else if !self.product_ids.is_empty() {
                return false;
            }
            if node_vendor_present {
                if let Some(expected) = self.vendor_id {
                    if !node_has_id(node, true, expected) {
                        return false;
                    }
                    matched = true;
                }
            } else if self.vendor_id.is_some() && !node_product_present {
                return false;
            }
            return matched;
        }
        self.names
            .iter()
            .any(|name| node_name_matches(node, name.as_str()))
    }
}

fn node_has_id(node: &AudioNode, vendor: bool, expected: u16) -> bool {
    let candidates = if vendor {
        if node.vendor_candidates.is_empty() {
            node.vendor_id.into_iter().collect::<Vec<_>>()
        } else {
            node.vendor_candidates.clone()
        }
    } else if node.product_candidates.is_empty() {
        node.product_id.into_iter().collect::<Vec<_>>()
    } else {
        node.product_candidates.clone()
    };
    candidates.into_iter().any(|value| value == expected)
}

fn node_name_matches(node: &AudioNode, expected_name: &str) -> bool {
    let raw_expected = normalize_name(expected_name);
    if raw_expected.len() < 4 || is_generic_name(&raw_expected) {
        return false;
    }
    let mut expected_variants = vec![raw_expected.clone()];
    if let Some(stripped) = raw_expected.strip_prefix("logitech")
        && stripped.len() >= 4
    {
        expected_variants.push(stripped.to_string());
    }
    let candidates: Vec<String> = [node.name.as_str(), node.description.as_str()]
        .into_iter()
        .flat_map(|value| {
            let normalized = normalize_name(value);
            let stripped = normalized
                .strip_prefix("logitech")
                .filter(|rest| rest.len() >= 4)
                .map(str::to_string);
            std::iter::once(normalized).chain(stripped)
        })
        .filter(|candidate| !candidate.is_empty() && !is_generic_name(candidate))
        .collect();
    expected_variants.iter().any(|expected| {
        candidates.iter().any(|candidate| {
            candidate == expected
                || candidate.contains(expected.as_str())
                || expected.contains(candidate.as_str())
        })
    })
}

fn normalize_name(value: &str) -> String {
    value
        .chars()
        .filter(|ch| ch.is_ascii_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn is_generic_name(value: &str) -> bool {
    matches!(
        value,
        "audio" | "headset" | "headphones" | "microphone" | "logitech" | "usb" | "analog"
    )
}

/// Discovers all PipeWire playback sinks and capture sources.
pub fn discover_audio_nodes() -> Result<Vec<AudioNode>, AudioError> {
    discover_audio_nodes_with(run_pactl)
}

/// Testable discovery entry point using a custom `pactl` runner.
pub fn discover_audio_nodes_with<F>(mut runner: F) -> Result<Vec<AudioNode>, AudioError>
where
    F: FnMut(&[String]) -> Result<String, AudioError>,
{
    let sink_args = vec![
        "--format=json".to_string(),
        "list".to_string(),
        "sinks".to_string(),
    ];
    let sinks_json = runner(&sink_args)?;
    let source_args = vec![
        "--format=json".to_string(),
        "list".to_string(),
        "sources".to_string(),
    ];
    let sources_json = runner(&source_args)?;
    let mut nodes = parse_nodes_json(&sinks_json, AudioNodeKind::Sink)?;
    nodes.extend(parse_nodes_json(&sources_json, AudioNodeKind::Source)?);
    Ok(nodes)
}

/// Parses one `pactl --format=json list sinks|sources` response.
pub fn parse_nodes_json(json: &str, kind: AudioNodeKind) -> Result<Vec<AudioNode>, AudioError> {
    let raw: Vec<RawNode> = serde_json::from_str(json)
        .map_err(|err| AudioError::Mixer(format!("failed to parse pactl node list: {err}")))?;
    let mut nodes = Vec::with_capacity(raw.len());
    for entry in raw {
        let Some(name) = entry.name.filter(|value| !value.trim().is_empty()) else {
            continue;
        };
        let properties = entry.properties.unwrap_or_default();
        let vendor_raw = property_string(&properties, "device.vendor.id");
        let product_raw = property_string(&properties, "device.product.id");
        let vendor_candidates = vendor_raw
            .as_deref()
            .map(parse_id_candidates)
            .unwrap_or_default();
        let product_candidates = product_raw
            .as_deref()
            .map(parse_id_candidates)
            .unwrap_or_default();
        let volume_percent = entry.volume.as_ref().and_then(parse_volume_percent);
        let muted = entry.mute.as_ref().and_then(parse_muted);
        nodes.push(AudioNode {
            name,
            description: entry.description.unwrap_or_default().trim().to_string(),
            kind,
            index: entry.index,
            vendor_id: vendor_candidates.first().copied(),
            product_id: product_candidates.first().copied(),
            volume_percent,
            muted,
            vendor_candidates,
            product_candidates,
        });
    }
    Ok(nodes)
}

#[derive(Deserialize)]
struct RawNode {
    name: Option<String>,
    description: Option<String>,
    index: Option<u32>,
    properties: Option<HashMap<String, serde_json::Value>>,
    volume: Option<HashMap<String, serde_json::Value>>,
    mute: Option<serde_json::Value>,
}

fn parse_volume_percent(volume: &HashMap<String, serde_json::Value>) -> Option<u8> {
    volume.values().find_map(|channel| {
        let value = channel.get("value_percent")?;
        let text = match value {
            serde_json::Value::String(text) => text.trim().trim_end_matches('%'),
            serde_json::Value::Number(number) => return number.as_u64().map(|v| v.min(100) as u8),
            _ => return None,
        };
        text.parse::<f32>()
            .ok()
            .map(|percent| percent.clamp(0.0, 100.0).round() as u8)
    })
}

fn parse_muted(value: &serde_json::Value) -> Option<bool> {
    match value {
        serde_json::Value::Bool(muted) => Some(*muted),
        serde_json::Value::String(text) => match text.trim().to_ascii_lowercase().as_str() {
            "yes" | "true" | "1" => Some(true),
            "no" | "false" | "0" => Some(false),
            _ => None,
        },
        serde_json::Value::Number(number) => number.as_u64().map(|v| v != 0),
        _ => None,
    }
}

fn property_string(properties: &HashMap<String, serde_json::Value>, key: &str) -> Option<String> {
    properties.get(key).and_then(|value| match value {
        serde_json::Value::String(text) => Some(text.clone()),
        serde_json::Value::Number(number) => Some(number.to_string()),
        _ => None,
    })
}

fn parse_id_candidates(raw: &str) -> Vec<u16> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut values = Vec::new();
    let lower = trimmed.to_ascii_lowercase();
    let hex_text = lower.strip_prefix("0x").unwrap_or(&lower);
    if let Ok(value) = u16::from_str_radix(hex_text, 16) {
        values.push(value);
    }
    if trimmed.chars().all(|ch| ch.is_ascii_digit())
        && let Ok(value) = trimmed.parse::<u16>()
        && !values.contains(&value)
    {
        values.push(value);
    }
    values
}

/// Returns nodes matching `identity`, preserving all candidates in discovery order.
///
/// LX-Hub-Next's own virtual equalizer nodes are always excluded so they can
/// never be selected as the physical playback sink (which would loop audio
/// back into the filter chain).
pub fn matching_nodes(
    nodes: &[AudioNode],
    identity: &DeviceIdentity,
    kind: AudioNodeKind,
) -> Vec<AudioNode> {
    nodes
        .iter()
        .filter(|node| {
            node.kind == kind
                && !node.name.starts_with("lxhub_eq_sink_")
                && !node.name.starts_with("lxhub_eq_out_")
                && node.description != "LX-Hub-Next Equalizer"
                && identity.matches(node)
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> &'static str {
        r#"[
          {
            "name": "alsa_output.usb-Logitech_G_PRO_X_Headset_0001-00.analog-stereo",
            "description": "G PRO X Headset Analog Stereo",
            "properties": {
              "device.vendor.id": "046d",
              "device.product.id": "0aaa"
            }
          },
          {
            "name": "alsa_output.usb-Logitech_G733_0002-00.analog-stereo",
            "description": "G733 Lightspeed Analog Stereo",
            "properties": {
              "device.vendor.id": "046d",
              "device.product.id": "0ab5"
            }
          }
        ]"#
    }

    fn identity(pid: u16) -> DeviceIdentity {
        DeviceIdentity::new(Some(0x046d), Some(pid), vec!["G PRO X Headset".into()])
    }

    #[test]
    fn parses_nodes_and_matches_exact_product_id() {
        let nodes = parse_nodes_json(fixture(), AudioNodeKind::Sink).unwrap();
        assert_eq!(nodes.len(), 2);
        let matched = matching_nodes(&nodes, &identity(0x0aaa), AudioNodeKind::Sink);
        assert_eq!(matched.len(), 1);
        assert!(matched[0].name.contains("G_PRO_X"));
    }

    #[test]
    fn unrelated_logitech_product_does_not_match() {
        let nodes = parse_nodes_json(fixture(), AudioNodeKind::Sink).unwrap();
        let matched = matching_nodes(&nodes, &identity(0x0af7), AudioNodeKind::Sink);
        assert!(matched.is_empty());
    }

    #[test]
    fn id_matching_accepts_decimal_and_prefixed_hex() {
        let nodes = parse_nodes_json(
            r#"[{"name":"sink","description":"Sink","properties":{"device.vendor.id":"0x046d","device.product.id":"2730"}}]"#,
            AudioNodeKind::Sink,
        )
        .unwrap();
        let matched = matching_nodes(&nodes, &identity(0x0aaa), AudioNodeKind::Sink);
        assert_eq!(matched.len(), 1);
    }

    #[test]
    fn name_fallback_only_used_without_node_ids() {
        let nodes = parse_nodes_json(
            r#"[{"name":"alsa_output.usb-G_PRO_X_Headset.analog-stereo","description":"G PRO X Headset Analog Stereo","properties":{}}]"#,
            AudioNodeKind::Sink,
        )
        .unwrap();
        let matched = matching_nodes(&nodes, &identity(0x0aaa), AudioNodeKind::Sink);
        assert_eq!(matched.len(), 1);
        let generic = DeviceIdentity::new(Some(0x046d), Some(0x0aaa), vec!["Logitech".into()]);
        assert!(matching_nodes(&nodes, &generic, AudioNodeKind::Sink).is_empty());
    }

    #[test]
    fn discovery_preserves_all_candidates_and_uses_json_format() {
        let mut calls = Vec::new();
        let nodes = discover_audio_nodes_with(|args| {
            calls.push(args.to_vec());
            if args.iter().any(|arg| arg == "sinks") {
                Ok(fixture().to_string())
            } else {
                Ok("[]".to_string())
            }
        })
        .unwrap();
        assert_eq!(nodes.len(), 2);
        assert_eq!(calls[0][0], "--format=json");
        assert_eq!(calls[1][0], "--format=json");
    }

    #[test]
    fn malformed_json_is_reported() {
        assert!(matches!(
            parse_nodes_json("not json", AudioNodeKind::Sink),
            Err(AudioError::Mixer(_))
        ));
    }

    #[test]
    fn discovery_propagates_runner_errors() {
        let err = discover_audio_nodes_with(|_| Err(AudioError::Mixer("pactl unavailable".into())))
            .unwrap_err();
        assert!(err.to_string().contains("pactl unavailable"));
    }

    #[test]
    fn matching_preserves_multiple_candidates_for_the_same_device() {
        let nodes = parse_nodes_json(
            r#"[
              {"name":"sink.analog","description":"G PRO X Analog","properties":{"device.vendor.id":"046d","device.product.id":"0aaa"}},
              {"name":"sink.usb","description":"G PRO X USB","properties":{"device.vendor.id":"046d","device.product.id":"0aaa"}}
            ]"#,
            AudioNodeKind::Sink,
        )
        .unwrap();
        let matched = matching_nodes(&nodes, &identity(0x0aaa), AudioNodeKind::Sink);
        assert_eq!(matched.len(), 2);
    }

    #[test]
    fn own_equalizer_nodes_are_never_matched_as_physical_devices() {
        let nodes = parse_nodes_json(
            r#"[
              {"name":"lxhub_eq_sink_g_pro_x_headset_0aaa","description":"LX-Hub-Next Equalizer","properties":{}},
              {"name":"lxhub_eq_out_g_pro_x_headset_0aaa","description":"LX-Hub-Next Equalizer","properties":{"device.vendor.id":"046d","device.product.id":"0aaa"}},
              {"name":"alsa_output.usb-Logitech_G_PRO_X_Headset-00.analog-stereo","description":"G PRO X Headset Analog Stereo","properties":{}}
            ]"#,
            AudioNodeKind::Sink,
        )
        .unwrap();
        let matched = matching_nodes(&nodes, &identity(0x0aaa), AudioNodeKind::Sink);
        assert_eq!(matched.len(), 1);
        assert!(matched[0].name.contains("alsa_output"));
    }

    #[test]
    fn kind_round_trips() {
        assert_eq!(AudioNodeKind::from_str("sink"), Some(AudioNodeKind::Sink));
        assert_eq!(
            AudioNodeKind::from_str("source"),
            Some(AudioNodeKind::Source)
        );
        assert_eq!(AudioNodeKind::from_str("other"), None);
        assert_eq!(AudioNodeKind::Sink.as_str(), "sink");
    }
}

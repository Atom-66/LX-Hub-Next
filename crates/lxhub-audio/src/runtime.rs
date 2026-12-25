//! PipeWire runtime helpers: command construction and JSON parsing for
//! loading the equalizer filter chain into the running session, updating
//! gains live and moving playback streams onto the equalizer sink.
//!
//! All functions are pure (strings in, arguments/values out) so they can be
//! unit-tested without a running PipeWire daemon.

use serde_json::Value;

/// Arguments for `pw-cli s <node-id> Props <json>` to update band gains live.
pub fn set_props_args(node_id: u32, props_json: &str) -> Vec<String> {
    vec!["s".to_string(), node_id.to_string(), "Props".to_string(), props_json.to_string()]
}

/// Arguments for `pw-link <output-port> <input-port>`.
pub fn pw_link_args(out_node: &str, channel: &str, target_sink: &str, target_channel: &str) -> Vec<String> {
    vec![
        format!("{out_node}:output_{channel}"),
        format!("{target_sink}:{target_channel}"),
    ]
}

/// Arguments for `pactl get-default-sink`.
pub fn default_sink_args() -> Vec<String> {
    vec!["get-default-sink".to_string()]
}

/// Parses the single-line output of `pactl get-default-sink`. Returns `None`
/// for empty output or PulseAudio's `n/a` placeholder.
pub fn parse_default_sink_output(text: &str) -> Option<String> {
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    if line.eq_ignore_ascii_case("n/a") {
        None
    } else {
        Some(line.to_string())
    }
}

/// Arguments for `pactl move-sink-input <index> <sink-name>`.
pub fn move_sink_input_args(index: u32, destination: &str) -> Vec<String> {
    vec![
        "move-sink-input".to_string(),
        index.to_string(),
        destination.to_string(),
    ]
}

/// Finds the PipeWire global node id for `node_name` in `pw-dump` JSON.
pub fn pw_dump_node_id(json: &str, node_name: &str) -> Option<u32> {
    let parsed: Value = serde_json::from_str(json).ok()?;
    let list = parsed.as_array()?;
    for object in list {
        let object_type = object.get("type").and_then(Value::as_str).unwrap_or("");
        if !object_type.ends_with("Node") && !object_type.contains(":Node") {
            continue;
        }
        let props = object
            .pointer("/info/props")
            .and_then(Value::as_object);
        let matches = props
            .and_then(|map| map.get("node.name"))
            .and_then(Value::as_str)
            == Some(node_name);
        if matches
            && let Some(id) = object.get("id").and_then(Value::as_u64)
        {
            return u32::try_from(id).ok();
        }
    }
    None
}

/// Whether `pw-dump` JSON already contains a link from `out_name` to
/// `target_name` (both ports must be real links, not just nodes existing).
pub fn pw_dump_has_link(json: &str, out_name: &str, target_name: &str) -> bool {
    let (Some(out_id), Some(target_id)) = (
        pw_dump_node_id(json, out_name),
        pw_dump_node_id(json, target_name),
    ) else {
        return false;
    };
    let Ok(parsed) = serde_json::from_str::<Value>(json) else {
        return false;
    };
    let Some(list) = parsed.as_array() else {
        return false;
    };
    list.iter().any(|object| {
        let object_type = object.get("type").and_then(Value::as_str).unwrap_or("");
        if !object_type.contains("Link") {
            return false;
        }
        let props = object.pointer("/info/props").and_then(Value::as_object);
        let output = props
            .and_then(|map| map.get("link.output.node"))
            .and_then(value_as_u32);
        let input = props
            .and_then(|map| map.get("link.input.node"))
            .and_then(value_as_u32);
        output == Some(out_id) && input == Some(target_id)
    })
}

fn value_as_u32(value: &Value) -> Option<u32> {
    match value {
        Value::Number(number) => number.as_u64().and_then(|v| u32::try_from(v).ok()),
        Value::String(text) => text.trim().parse::<u32>().ok(),
        _ => None,
    }
}

/// Returns the numeric pactl index of the sink called `name`.
pub fn pactl_sink_index(json: &str, name: &str) -> Option<u32> {
    let parsed: Value = serde_json::from_str(json).ok()?;
    parsed.as_array()?.iter().find_map(|sink| {
        let sink_name = sink.get("name").and_then(Value::as_str)?;
        if sink_name == name {
            sink.get("index").and_then(value_as_u32)
        } else {
            None
        }
    })
}

/// Parses `pactl --format=json list sink-inputs` and returns indices of
/// streams that play directly into the physical `target_index` and should be
/// moved onto the equalizer sink.
///
/// Streams belonging to the equalizer's own playback node are skipped to
/// avoid routing the filter output back into its input (feedback loop).
pub fn sink_inputs_to_reroute(
    json: &str,
    target_index: u32,
    skip_node_prefix: &str,
    skip_media_name: &str,
) -> Vec<u32> {
    let Ok(parsed) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let Some(list) = parsed.as_array() else {
        return Vec::new();
    };
    let mut result = Vec::new();
    for input in list {
        let Some(index) = input.get("index").and_then(value_as_u32) else {
            continue;
        };
        let sink = input
            .get("sink")
            .and_then(value_as_u32)
            .or_else(|| input.get("sink_index").and_then(value_as_u32));
        if sink != Some(target_index) {
            continue;
        }
        let props = input.get("properties").and_then(Value::as_object);
        let node_name = props
            .and_then(|map| map.get("node.name"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !skip_node_prefix.is_empty() && node_name.starts_with(skip_node_prefix) {
            continue;
        }
        let media_name = props
            .and_then(|map| map.get("media.name"))
            .and_then(Value::as_str)
            .or_else(|| input.get("media_name").and_then(Value::as_str))
            .unwrap_or("");
        if !skip_media_name.is_empty() && media_name == skip_media_name {
            continue;
        }
        result.push(index);
    }
    result
}

/// Extracts an error tail from `pw-cli`/PipeWire output, bounded for UI use.
pub fn output_tail(text: &str, max_lines: usize) -> String {
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let start = lines.len().saturating_sub(max_lines);
    lines[start..].join(" | ")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = r#"[
      {"id": 35, "type": "PipeWire:Interface:Node", "info": {"props": {"node.name": "face_headset", "media.class": "Audio/Sink"}}},
      {"id": 36, "type": "PipeWire:Interface:Node", "info": {"props": {"node.name": "lxhub_eq_sink_0aaa", "media.class": "Audio/Sink"}}},
      {"id": 37, "type": "PipeWire:Interface:Node", "info": {"props": {"node.name": "lxhub_eq_out_0aaa", "media.class": "Stream/Output/Audio"}}},
      {"id": 70, "type": "PipeWire:Interface:Link", "info": {"props": {"link.output.node": 37, "link.input.node": 35}}}
    ]"#;

    #[test]
    fn finds_node_ids_and_links() {
        assert_eq!(pw_dump_node_id(DUMP, "face_headset"), Some(35));
        assert_eq!(pw_dump_node_id(DUMP, "lxhub_eq_push"), None);
        assert!(pw_dump_has_link(
            DUMP,
            "lxhub_eq_out_0aaa",
            "face_headset"
        ));
        assert!(!pw_dump_has_link(
            DUMP,
            "lxhub_eq_out_0aaa",
            "lxhub_eq_sink_0aaa"
        ));
    }

    #[test]
    fn builds_live_props_and_routing_arguments() {
        assert_eq!(
            set_props_args(36, "{ \"params\": [] }"),
            vec!["s", "36", "Props", "{ \"params\": [] }"]
        );
        assert_eq!(
            pw_link_args("lxhub_eq_out", "FL", "face_headset", "playback_FL"),
            vec![
                "lxhub_eq_out:output_FL",
                "face_headset:playback_FL"
            ]
        );
        assert_eq!(
            move_sink_input_args(91, "lxhub_eq_sink"),
            vec!["move-sink-input", "91", "lxhub_eq_sink"]
        );
    }

    #[test]
    fn parses_default_sink_command_output() {
        assert_eq!(default_sink_args(), vec!["get-default-sink"]);
        assert_eq!(
            parse_default_sink_output("alsa_output.pci-0000_00_1f.3.analog-stereo\n"),
            Some("alsa_output.pci-0000_00_1f.3.analog-stereo".to_string())
        );
        assert_eq!(parse_default_sink_output("  viro-plus  \n"), Some("viro-plus".to_string()));
        assert_eq!(parse_default_sink_output("n/a\n"), None);
        assert_eq!(parse_default_sink_output(" \n"), None);
    }

    #[test]
    fn parses_sink_index() {
        let sinks = r#"[{"index": 42, "name": "lxhub_eq_sink_0aaa"}, {"index": 50, "name": "face_headset"}]"#;
        assert_eq!(pactl_sink_index(sinks, "face_headset"), Some(50));
        assert_eq!(pactl_sink_index(sinks, "missing"), None);
    }

    #[test]
    fn reroutes_only_streams_on_target_and_skips_filter_output() {
        let inputs = r#"[
          {"index": 58, "sink": 50, "properties": {"node.name": "lxhub_eq_out_0aaa", "media.name": "LX-Hub-Next Equalizer"}},
          {"index": 91, "sink": 50, "properties": {"node.name": "Firefox", "media.name": "Music"}},
          {"index": 92, "sink": 57, "properties": {"node.name": "Spotify", "media.name": "Song"}},
          {"index": 93, "sink": 50, "properties": {"node.name": "Other", "media.name": "LX-Hub-Next Equalizer"}}
        ]"#;
        assert_eq!(
            sink_inputs_to_reroute(inputs, 50, "lxhub_eq_out_", "LX-Hub-Next Equalizer"),
            vec![91]
        );
        assert!(sink_inputs_to_reroute("not json", 50, "", "").is_empty());
    }

    #[test]
    fn tail_is_bounded_and_strips_blank_lines() {
        assert_eq!(
            output_tail("a\n\nb\nc\nd\n", 2),
            "c | d"
        );
    }
}

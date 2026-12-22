//! Equalizer curve state, preset curves, and PipeWire `filter-chain`
//! configuration generators.
//!
//! The curve model is hardware-agnostic. [`EqState::filter_chain_config`] and
//! [`EqState::filter_chain_module_args`] render a serial biquad graph that is
//! loaded into the running PipeWire daemon (via `pw-cli load-module`); the
//! generated standalone config file is a diagnostic snapshot only and never
//! touches the user's PipeWire configuration. Hardware equalizers driven over
//! HID++ live in [`crate::hidpp`].

use std::fs;
use std::path::{Path, PathBuf};

use lxhub_core::{EqPreset, clamp_eq_db, eq_band_labels};

use crate::AudioError;

/// Largest equalizer supported by LX-Hub-Next descriptors.
pub const MAX_BANDS: usize = 10;

/// File name written by [`EqState::save_filter_chain`].
pub const FILTER_CHAIN_FILE: &str = "eq-chain.conf";

/// Fixed description prefix of the generated virtual equalizer sink.
pub const EQ_SINK_DESCRIPTION: &str = "LX-Hub-Next Equalizer";

/// Normalizes a device key into a safe PipeWire node-name suffix.
pub fn sanitize_node_key(raw: &str) -> String {
    let mut key = String::new();
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            key.push(ch.to_ascii_lowercase());
        } else if !key.ends_with('_') {
            key.push('_');
        }
    }
    let key = key.trim_matches('_').to_string();
    if key.is_empty() {
        "default".to_string()
    } else {
        key
    }
}

/// Returns the unique `(virtual_sink, playback_stream)` PipeWire node names
/// for one audio device. Reusing a deterministic name per device prevents
/// duplicated virtual sinks when the app reconnects or restarts.
pub fn eq_node_names(device_key: &str) -> (String, String) {
    let key = sanitize_node_key(device_key);
    (format!("lxhub_eq_sink_{key}"), format!("lxhub_eq_out_{key}"))
}

/// Active equalizer curve: a fixed band count plus clamped per-band gains.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EqState {
    bands: u8,
    gains: Vec<i8>,
}

impl EqState {
    /// Creates a flat curve with `bands` bands (clamped to `0..=MAX_BANDS`).
    pub fn new(bands: u8) -> Self {
        let bands = bands.min(MAX_BANDS as u8);
        Self {
            bands,
            gains: vec![0; usize::from(bands)],
        }
    }

    /// Number of equalizer bands.
    pub fn bands(&self) -> u8 {
        self.bands
    }

    /// Current gains in dB, one per band.
    pub fn gains(&self) -> &[i8] {
        &self.gains
    }

    /// Sets one band and returns the clamped gain that was stored.
    pub fn set_band(&mut self, index: usize, db: i8) -> Result<i8, AudioError> {
        let slot = self.gains.get_mut(index).ok_or_else(|| {
            AudioError::InvalidValue(format!(
                "band index {index} out of range for {} bands",
                self.bands
            ))
        })?;
        let clamped = clamp_eq_db(db);
        *slot = clamped;
        Ok(clamped)
    }

    /// Replaces the whole curve with a built-in preset.
    pub fn apply_preset(&mut self, preset: EqPreset) {
        self.gains = preset.gains(self.bands);
    }

    /// Replaces the whole curve with arbitrary gains, clamping values and
    /// zero-padding/truncating to the band count.
    pub fn apply_gains(&mut self, gains: &[i8]) {
        for (index, slot) in self.gains.iter_mut().enumerate() {
            *slot = clamp_eq_db(gains.get(index).copied().unwrap_or(0));
        }
    }

    /// Resets every band to 0 dB.
    pub fn reset(&mut self) {
        self.gains.iter_mut().for_each(|gain| *gain = 0);
    }

    /// Whether every band is currently at 0 dB.
    pub fn is_flat(&self) -> bool {
        self.gains.iter().all(|gain| *gain == 0)
    }

    /// Name of the biquad control exposed by the graph for `index`.
    pub fn control_name(&self, index: usize) -> String {
        format!("eq_{index}:Gain")
    }

    /// SPA `Props` payload that updates all band gains at runtime:
    /// `{ "params": [ "eq_0:Gain", 6.0, ... ] }`.
    pub fn gain_props_json(&self) -> String {
        let mut params = String::new();
        for (index, gain) in self.gains.iter().enumerate() {
            if index > 0 {
                params.push_str(", ");
            }
            params.push_str(&format!(
                "\"{}\", {:.1}",
                self.control_name(index),
                f64::from(*gain)
            ));
        }
        format!("{{ \"params\": [ {params} ] }}")
    }

    /// The serial biquad chain: `nodes = [ ... ]` plus optional `links`.
    ///
    /// Every band is chained from the previous band's output to the next
    /// band's input. Parallel `inputs`/`outputs` lists are intentionally
    /// omitted so PipeWire exposes one graph input (first band) and one graph
    /// output (last band) and duplicates the chain for stereo channels.
    fn render_graph_parts(&self) -> (String, String) {
        let frequencies = eq_band_frequencies_hz(self.bands);
        let total = self.gains.len();
        let node_lines: Vec<String> = self
            .gains
            .iter()
            .enumerate()
            .map(|(index, gain)| {
                let freq = frequencies.get(index).copied().unwrap_or(1000);
                let label = band_filter_label(index, total);
                let q = if label == "bq_lowshelf" || label == "bq_highshelf" {
                    1.0
                } else {
                    1.41
                };
                format!(
                    "{{ type = builtin label = {label} name = eq_{index} control = {{ \"Freq\" = {freq}.0 \"Q\" = {q:.2} \"Gain\" = {gain}.0 }} }}"
                )
            })
            .collect();
        let mut links = String::new();
        if total > 1 {
            let lines: Vec<String> = (0..total - 1)
                .map(|index| {
                    format!(
                        "{{ output = \"eq_{index}:Out\" input = \"eq_{}:In\" }}",
                        index + 1
                    )
                })
                .collect();
            links = format!(" links = [ {} ]", lines.join(", "));
        }
        (node_lines.join(", "), links)
    }

    /// Single-line SPA module arguments for
    /// `pw-cli load-module libpipewire-module-filter-chain <args>`.
    ///
    /// The capture node is a virtual `Audio/Sink`; the playback node is
    /// passive and targets the selected physical sink so WirePlumber (and the
    /// explicit link fallback in LX-Hub-Next) routes filtered audio to that
    /// exact device.
    pub fn filter_chain_module_args(
        &self,
        sink_name: &str,
        out_name: &str,
        target_sink: &str,
        description: &str,
    ) -> String {
        let (nodes, links) = self.render_graph_parts();
        let sink_name = escape_spa_value(sink_name);
        let out_name = escape_spa_value(out_name);
        let description = escape_spa_value(description);
        let target = target_sink.trim();
        let target_prop = if target.is_empty() {
            String::new()
        } else {
            format!(" node.target = \"{}\"", escape_spa_value(target))
        };
        format!(
            "{{ node.description = \"{description}\" media.name = \"{description}\" \
             filter.graph = {{ nodes = [ {nodes} ]{links} }} \
             audio.channels = 2 audio.position = [ FL FR ] \
             capture.props = {{ node.name = \"{sink_name}\" node.description = \"{description}\" media.class = Audio/Sink }} \
             playback.props = {{ node.name = \"{out_name}\" node.description = \"{description}\" node.passive = true{target_prop} }} }}"
        )
    }

    /// Renders a standalone diagnostic `filter-chain` config file for this
    /// curve. The file is written under LX-Hub-Next's own config directory; it
    /// is never installed into the user's PipeWire configuration.
    pub fn filter_chain_config_for_sink(
        &self,
        sink_name: &str,
        out_name: &str,
        target_sink: &str,
    ) -> String {
        let args =
            self.filter_chain_module_args(sink_name, out_name, target_sink, EQ_SINK_DESCRIPTION);
        format!(
            "# Generated by LX-Hub-Next — PipeWire filter-chain equalizer diagnostic snapshot.\n\
             # Runtime instances are loaded into the existing PipeWire daemon via pw-cli;\n\
             # this file is not part of the user's PipeWire configuration.\n\
             context.properties = {{ log.level = 0 }}\n\
             context.spa-libs = {{ audio.convert.* = audioconvert/libspa-audioconvert }}\n\
             context.modules = [\n\
             \x20 {{ name = libpipewire-module-filter-chain\n\
             \x20   args = {args}\n\
             \x20 }}\n\
             ]\n"
        )
    }

    /// Renders a standalone config for `sink_name` with its matching output
    /// node name and no explicit routing target.
    pub fn filter_chain_config(&self, sink_name: &str) -> String {
        let out_name = format!("{sink_name}_out");
        self.filter_chain_config_for_sink(sink_name, &out_name, "")
    }

    /// Writes a diagnostic filter-chain config to `dir/eq-chain.conf` and
    /// returns its path.
    pub fn save_filter_chain(&self, dir: &Path) -> Result<PathBuf, AudioError> {
        let (sink, out) = eq_node_names("default");
        write_filter_chain_atomic(dir, &self.filter_chain_config_for_sink(&sink, &out, ""))
    }

    /// Writes a targeted filter-chain config to `dir/eq-chain.conf` and returns its path.
    pub fn save_filter_chain_for_sink(
        &self,
        dir: &Path,
        sink_name: &str,
        out_name: &str,
        target_sink: &str,
    ) -> Result<PathBuf, AudioError> {
        write_filter_chain_atomic(
            dir,
            &self.filter_chain_config_for_sink(sink_name, out_name, target_sink),
        )
    }
}

/// Biquad label assigned to band `index` of a `total`-band serial equalizer.
/// The outer bands use shelves so the curve also covers the extremes beyond
/// the first/last centre frequency.
pub fn band_filter_label(index: usize, total: usize) -> &'static str {
    if total > 1 && index == 0 {
        "bq_lowshelf"
    } else if total > 1 && index + 1 == total {
        "bq_highshelf"
    } else {
        "bq_peaking"
    }
}

fn escape_spa_value(value: &str) -> String {
    value
        .chars()
        .flat_map(|ch| match ch {
            '\\' => vec!['\\', '\\'],
            '"' => vec!['\\', '"'],
            '\n' => vec!['\\', 'n'],
            '\r' => vec!['\\', 'r'],
            '\t' => vec!['\\', 't'],
            other => vec![other],
        })
        .collect()
}

fn write_filter_chain_atomic(dir: &Path, contents: &str) -> Result<PathBuf, AudioError> {
    fs::create_dir_all(dir)?;
    let path = dir.join(FILTER_CHAIN_FILE);
    let temp = dir.join(format!(".{FILTER_CHAIN_FILE}.tmp-{}", std::process::id()));
    fs::write(&temp, contents)?;
    if let Err(err) = fs::rename(&temp, &path) {
        let _ = fs::remove_file(&temp);
        return Err(err.into());
    }
    Ok(path)
}

/// Centre frequencies (Hz) for the supported band counts.
///
/// Unknown band counts yield an empty list.
pub fn eq_band_frequencies_hz(bands: u8) -> Vec<u32> {
    eq_band_labels(bands)
        .iter()
        .map(|label| parse_hz(label))
        .collect()
}

fn parse_hz(label: &str) -> u32 {
    match label.strip_suffix('k') {
        Some(kilo) => kilo.parse::<u32>().unwrap_or(1) * 1000,
        None => label.parse::<u32>().unwrap_or(1000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_core::{EQ_MAX_DB, EQ_MIN_DB};

    #[test]
    fn new_state_is_flat_and_clamped_band_count() {
        let state = EqState::new(10);
        assert_eq!(state.bands(), 10);
        assert!(state.is_flat());
        assert_eq!(EqState::new(99).bands(), MAX_BANDS as u8);
    }

    #[test]
    fn set_band_clamps_and_rejects_bad_index() {
        let mut state = EqState::new(5);
        assert_eq!(state.set_band(1, 99).unwrap(), EQ_MAX_DB);
        assert_eq!(state.gains()[1], EQ_MAX_DB);
        assert_eq!(state.set_band(2, -99).unwrap(), EQ_MIN_DB);
        assert!(matches!(
            state.set_band(5, 0),
            Err(AudioError::InvalidValue(_))
        ));
    }

    #[test]
    fn preset_replaces_curve() {
        let mut state = EqState::new(10);
        state.apply_preset(EqPreset::Bass);
        assert_eq!(state.gains(), &[8, 6, 4, 2, 0, 0, 0, 0, 0, 0]);
        state.reset();
        assert!(state.is_flat());
    }

    #[test]
    fn apply_gains_clamps_and_pads_to_band_count() {
        let mut state = EqState::new(5);
        state.apply_gains(&[20, -20, 3]);
        assert_eq!(state.gains(), &[12, -12, 3, 0, 0]);
        state.apply_gains(&[1, 2, 3, 4, 5, 6, 7]);
        assert_eq!(state.gains(), &[1, 2, 3, 4, 5]);
    }

    #[test]
    fn frequencies_parse_from_labels() {
        assert_eq!(eq_band_frequencies_hz(5), vec![80, 240, 750, 2200, 6600]);
        assert_eq!(eq_band_frequencies_hz(10).len(), 10);
        assert!(eq_band_frequencies_hz(7).is_empty());
    }

    #[test]
    fn filter_chain_config_chains_biquads_serially() {
        let mut state = EqState::new(5);
        state.set_band(0, 6).unwrap();
        let config = state.filter_chain_config("lxhub_eq_sink");
        assert!(config.contains("libpipewire-module-filter-chain"));
        assert!(config.contains("node.name = \"lxhub_eq_sink\""));
        assert!(config.contains("node.name = \"lxhub_eq_sink_out\""));
        for index in 0..5 {
            assert!(config.contains(&format!("name = eq_{index}")));
        }
        for pair in 0..4 {
            assert!(config.contains(&format!(
                "{{ output = \"eq_{pair}:Out\" input = \"eq_{}:In\" }}",
                pair + 1
            )));
        }
        assert!(config.contains("\"Gain\" = 6.0"));
        assert!(config.contains("\"Freq\" = 80.0"));
        assert!(config.contains("label = bq_lowshelf name = eq_0"));
        assert!(config.contains("label = bq_highshelf name = eq_4"));
        // No parallel input/output arrays: they break the serial chain.
        assert!(!config.contains("inputs = ["));
        assert!(!config.contains("outputs = ["));
    }

    #[test]
    fn module_args_are_single_line_with_unique_nodes() {
        let mut state = EqState::new(5);
        state.apply_preset(EqPreset::Bass);
        let (sink, out) = eq_node_names("g-pro-x-headset");
        assert_eq!(sink, "lxhub_eq_sink_g_pro_x_headset");
        assert_eq!(out, "lxhub_eq_out_g_pro_x_headset");
        let args = state.filter_chain_module_args(
            &sink,
            &out,
            "alsa_output.usb-Logitech_G_PRO_X-00.analog-stereo",
            "LX-Hub-Next Equalizer",
        );
        assert!(!args.contains('\n'));
        assert!(args.contains("node.name = \"lxhub_eq_sink_g_pro_x_headset\""));
        assert!(args.contains("node.name = \"lxhub_eq_out_g_pro_x_headset\""));
        assert!(args.contains(
            "node.target = \"alsa_output.usb-Logitech_G_PRO_X-00.analog-stereo\""
        ));
        assert!(args.contains("links = ["));
        assert!(args.contains("capture.props = { node.name"));
    }

    #[test]
    fn save_filter_chain_writes_config_file() {
        let dir = std::env::temp_dir().join(format!("lxhub-eq-test-{}", std::process::id()));
        let mut state = EqState::new(5);
        state.set_band(0, 3).unwrap();
        let path = state.save_filter_chain(&dir).unwrap();
        let written = std::fs::read_to_string(&path).unwrap();
        assert!(written.contains("eq_4"));
        assert!(written.contains("lxhub_eq_sink_default"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn targeted_filter_chain_routes_to_explicit_sink() {
        let state = EqState::new(5);
        let config = state.filter_chain_config_for_sink(
            "lxhub_eq_sink_g_pro_x",
            "lxhub_eq_out_g_pro_x",
            "alsa_output.usb-Logitech_G_PRO_X_Headset-00.analog-stereo",
        );
        assert!(config.contains("node.name = \"lxhub_eq_sink_g_pro_x\""));
        assert!(config.contains("node.name = \"lxhub_eq_out_g_pro_x\""));
        assert!(config.contains(
            "node.target = \"alsa_output.usb-Logitech_G_PRO_X_Headset-00.analog-stereo\""
        ));
        assert!(config.contains("media.class = Audio/Sink"));
        assert!(!config.contains("@DEFAULT_SINK@"));
        assert!(!config.contains("@DEFAULT_SOURCE@"));
        assert!(config.contains("node.passive = true"));
    }

    #[test]
    fn targeted_filter_chain_escapes_node_names() {
        let state = EqState::new(5);
        let config = state.filter_chain_config_for_sink("sink\"name", "out\\name", "target\\name");
        assert!(config.contains("node.name = \"sink\\\"name\""));
        assert!(config.contains("node.name = \"out\\\\name\""));
        assert!(config.contains("node.target = \"target\\\\name\""));
    }

    #[test]
    fn gain_props_json_contains_every_band() {
        let mut state = EqState::new(3);
        state.apply_gains(&[6, -12, 0]);
        assert_eq!(
            state.gain_props_json(),
            "{ \"params\": [ \"eq_0:Gain\", 6.0, \"eq_1:Gain\", -12.0, \"eq_2:Gain\", 0.0 ] }"
        );
    }

    #[test]
    fn node_names_sanitize_and_fallback() {
        assert_eq!(sanitize_node_key("G PRO X/Headset"), "g_pro_x_headset");
        assert_eq!(sanitize_node_key(""), "default");
        assert_eq!(
            eq_node_names("g733-lightspeed"),
            (
                "lxhub_eq_sink_g733_lightspeed".to_string(),
                "lxhub_eq_out_g733_lightspeed".to_string()
            )
        );
    }

    #[test]
    fn save_filter_chain_for_sink_reports_write_errors() {
        let parent = std::env::temp_dir().join(format!(
            "lxhub-eq-file-{}-{}",
            std::process::id(),
            "write-error"
        ));
        let _ = std::fs::remove_file(&parent);
        std::fs::write(&parent, b"not a directory").unwrap();
        let state = EqState::new(5);
        let err = state
            .save_filter_chain_for_sink(&parent, "lxhub_eq_sink", "lxhub_eq_out", "sink0")
            .unwrap_err();
        assert!(matches!(err, AudioError::Io(_)));
        let _ = std::fs::remove_file(&parent);
    }
}

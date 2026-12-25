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

use lxhub_core::{EqPreset, clamp_eq_db, clamp_eq_preamp_db, eq_band_labels};

use crate::AudioError;

/// Largest equalizer supported by LX-Hub-Next descriptors.
pub const MAX_BANDS: usize = 10;

/// File name written by [`EqState::save_filter_chain`].
pub const FILTER_CHAIN_FILE: &str = "eq-chain.conf";

/// Fixed description prefix of the generated virtual equalizer sink.
pub const EQ_SINK_DESCRIPTION: &str = "LX-Hub-Next Equalizer";

/// PipeWire filter-graph node name for the broadband preamp stage.
pub const EQ_PREAMP_NODE_NAME: &str = "eq_preamp";

/// SPA Props control name for the broadband preamp gain (dB).
pub const EQ_PREAMP_CONTROL_NAME: &str = "eq_preamp:Gain";

/// Maximally flat Butterworth shelf Q (`1 / sqrt(2)`), matching PipeWire's
/// `BIQUAD_DEFAULT_Q` so `bq_lowshelf`/`bq_highshelf` do not overshoot.
pub const EQ_SHELF_Q: f64 = std::f64::consts::FRAC_1_SQRT_2;

/// Q factor used for peaking equalizer bands (~1-octave bandwidth).
pub const EQ_PEAKING_Q: f64 = 1.41;

/// Reference sample rate used when evaluating the filter-chain frequency response.
pub const EQ_SAMPLE_RATE_HZ: f64 = 48_000.0;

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

/// Active equalizer curve: a fixed band count, clamped per-band gains, and
/// headroom preamp state (auto-preamp enabled by default).
#[derive(Debug, Clone, PartialEq)]
pub struct EqState {
    bands: u8,
    gains: Vec<i8>,
    auto_preamp: bool,
    manual_preamp_db: f32,
}

impl EqState {
    /// Creates a flat curve with `bands` bands (clamped to `0..=MAX_BANDS`)
    /// and automatic headroom compensation enabled.
    pub fn new(bands: u8) -> Self {
        let bands = bands.min(MAX_BANDS as u8);
        Self {
            bands,
            gains: vec![0; usize::from(bands)],
            auto_preamp: true,
            manual_preamp_db: 0.0,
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

    /// Whether automatic headroom attenuation (auto-preamp) is active.
    pub fn auto_preamp(&self) -> bool {
        self.auto_preamp
    }

    /// Stored manual preamp gain in dB (used when `auto_preamp` is false).
    pub fn manual_preamp_db(&self) -> f32 {
        self.manual_preamp_db
    }

    /// Effective preamp gain (dB) applied ahead of the biquad chain.
    ///
    /// When `auto_preamp` is enabled, this automatically attenuates the input
    /// by the peak positive combined response of the serial biquad chain so
    /// the output never exceeds `0.0 dBFS`.
    pub fn effective_preamp_db(&self) -> f32 {
        if self.auto_preamp {
            auto_preamp_db(self.bands, &self.gains)
        } else {
            self.manual_preamp_db
        }
    }

    /// Enables or disables automatic headroom compensation.
    pub fn set_auto_preamp(&mut self, enabled: bool) {
        self.auto_preamp = enabled;
    }

    /// Sets the manual preamp gain (clamped to `EQ_PREAMP_MIN_DB..=EQ_PREAMP_MAX_DB`).
    pub fn set_preamp_db(&mut self, db: f32) -> f32 {
        let clamped = clamp_eq_preamp_db(db);
        self.manual_preamp_db = clamped;
        clamped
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

    /// Whether the entire filter chain is a unity no-op and can be bypassed
    /// cleanly without creating a virtual sink.
    pub fn is_bypassed(&self) -> bool {
        self.is_flat() && self.effective_preamp_db().abs() < 0.05
    }

    /// Name of the broadband preamp control exposed by the graph.
    pub fn preamp_control_name(&self) -> &'static str {
        EQ_PREAMP_CONTROL_NAME
    }

    /// Name of the biquad control exposed by the graph for `index`.
    pub fn control_name(&self, index: usize) -> String {
        format!("eq_{index}:Gain")
    }

    /// SPA `Props` payload that updates the preamp and all band gains
    /// atomically in one PipeWire call:
    /// `{ "params": [ "eq_preamp:Gain", -6.0, "eq_0:Gain", 6.0, ... ] }`.
    pub fn gain_props_json(&self) -> String {
        if self.gains.is_empty() {
            return "{ \"params\": [  ] }".to_string();
        }
        let mut params = format!(
            "\"{}\", {:.1}",
            self.preamp_control_name(),
            f64::from(self.effective_preamp_db())
        );
        for (index, gain) in self.gains.iter().enumerate() {
            params.push_str(&format!(
                ", \"{}\", {:.1}",
                self.control_name(index),
                f64::from(*gain)
            ));
        }
        format!("{{ \"params\": [ {params} ] }}")
    }

    /// The serial biquad chain: broadband preamp followed by all EQ bands,
    /// plus serial `links`.
    ///
    /// The preamp uses PipeWire's `bq_highshelf` at `Freq = 0.0 Hz`, which
    /// evaluates to a flat, zero-phase linear gain `10^(Gain/20)` ahead of
    /// the first band so boosted curves never clip above `0 dBFS`.
    /// Parallel `inputs`/`outputs` lists are intentionally omitted so PipeWire
    /// exposes one graph input (preamp) and one graph output (last band) and
    /// duplicates the chain independently for `FL` and `FR`.
    fn render_graph_parts(&self) -> (String, String) {
        let total = self.gains.len();
        if total == 0 {
            return (String::new(), String::new());
        }
        let frequencies = eq_band_frequencies_hz(self.bands);
        let preamp = f64::from(self.effective_preamp_db());
        let mut node_lines = Vec::with_capacity(total + 1);
        node_lines.push(format!(
            "{{ type = builtin label = bq_highshelf name = {EQ_PREAMP_NODE_NAME} control = {{ \"Freq\" = 0.0 \"Q\" = {EQ_SHELF_Q:.4} \"Gain\" = {preamp:.1} }} }}"
        ));
        for (index, gain) in self.gains.iter().enumerate() {
            let freq = frequencies.get(index).copied().unwrap_or(1000);
            let label = band_filter_label(index, total);
            let q = if label == "bq_lowshelf" || label == "bq_highshelf" {
                EQ_SHELF_Q
            } else {
                EQ_PEAKING_Q
            };
            node_lines.push(format!(
                "{{ type = builtin label = {label} name = eq_{index} control = {{ \"Freq\" = {freq}.0 \"Q\" = {q:.4} \"Gain\" = {gain}.0 }} }}"
            ));
        }
        let mut link_lines = Vec::with_capacity(total);
        link_lines.push(format!(
            "{{ output = \"{EQ_PREAMP_NODE_NAME}:Out\" input = \"eq_0:In\" }}"
        ));
        for index in 0..total - 1 {
            link_lines.push(format!(
                "{{ output = \"eq_{index}:Out\" input = \"eq_{}:In\" }}",
                index + 1
            ));
        }
        let links = format!(" links = [ {} ]", link_lines.join(", "));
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
            let escaped = escape_spa_value(target);
            format!(" node.target = \"{escaped}\" target.object = \"{escaped}\"")
        };
        format!(
            "{{ node.description = \"{description}\" media.name = \"{description}\" \
             filter.graph = {{ nodes = [ {nodes} ]{links} }} \
             audio.channels = 2 audio.position = [ FL FR ] \
             capture.props = {{ node.name = \"{sink_name}\" node.description = \"{description}\" media.class = Audio/Sink priority.session = 0 }} \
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

struct Biquad {
    b0: f64,
    b1: f64,
    b2: f64,
    a0: f64,
    a1: f64,
    a2: f64,
}

impl Biquad {
    fn peaking(gain_db: f64, freq_hz: f64, q: f64, sample_rate: f64) -> Self {
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * freq_hz / sample_rate;
        let alpha = w0.sin() / (2.0 * q);
        let cos = w0.cos();
        Self {
            b0: 1.0 + alpha * a,
            b1: -2.0 * cos,
            b2: 1.0 - alpha * a,
            a0: 1.0 + alpha / a,
            a1: -2.0 * cos,
            a2: 1.0 - alpha / a,
        }
    }

    fn low_shelf(gain_db: f64, freq_hz: f64, q: f64, sample_rate: f64) -> Self {
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * freq_hz / sample_rate;
        let cos = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let k2 = 2.0 * a.sqrt() * alpha;
        let a_plus = a + 1.0;
        let a_minus = a - 1.0;
        Self {
            b0: a * (a_plus - a_minus * cos + k2),
            b1: 2.0 * a * (a_minus - a_plus * cos),
            b2: a * (a_plus - a_minus * cos - k2),
            a0: a_plus + a_minus * cos + k2,
            a1: -2.0 * (a_minus + a_plus * cos),
            a2: a_plus + a_minus * cos - k2,
        }
    }

    fn high_shelf(gain_db: f64, freq_hz: f64, q: f64, sample_rate: f64) -> Self {
        let a = 10.0_f64.powf(gain_db / 40.0);
        let w0 = 2.0 * std::f64::consts::PI * freq_hz / sample_rate;
        let cos = w0.cos();
        let alpha = w0.sin() / (2.0 * q);
        let k2 = 2.0 * a.sqrt() * alpha;
        let a_plus = a + 1.0;
        let a_minus = a - 1.0;
        Self {
            b0: a * (a_plus + a_minus * cos + k2),
            b1: -2.0 * a * (a_minus + a_plus * cos),
            b2: a * (a_plus + a_minus * cos - k2),
            a0: a_plus - a_minus * cos + k2,
            a1: 2.0 * (a_minus - a_plus * cos),
            a2: a_plus - a_minus * cos - k2,
        }
    }

    fn magnitude_db(&self, freq_hz: f64, sample_rate: f64) -> f64 {
        if self.a0 == 0.0 {
            return 0.0;
        }
        let w = 2.0 * std::f64::consts::PI * freq_hz / sample_rate;
        let cos1 = w.cos();
        let sin1 = w.sin();
        let cos2 = (2.0 * w).cos();
        let sin2 = (2.0 * w).sin();
        let num_re = self.b0 + self.b1 * cos1 + self.b2 * cos2;
        let num_im = -(self.b1 * sin1 + self.b2 * sin2);
        let den_re = self.a0 + self.a1 * cos1 + self.a2 * cos2;
        let den_im = -(self.a1 * sin1 + self.a2 * sin2);
        let num = num_re.hypot(num_im);
        let den = den_re.hypot(den_im);
        if den == 0.0 || num == 0.0 {
            0.0
        } else {
            20.0 * (num / den).log10()
        }
    }
}

/// Combined magnitude response (dB) of the serial PipeWire biquad chain
/// including `preamp_db` at frequency `freq_hz`.
pub fn eq_response_db(
    bands: u8,
    gains: &[i8],
    preamp_db: f64,
    freq_hz: f64,
    sample_rate: f64,
) -> f64 {
    let frequencies = eq_band_frequencies_hz(bands);
    let total = gains.len().min(usize::from(bands));
    let mut total_db = preamp_db;
    for (index, &gain) in gains.iter().take(total).enumerate() {
        if gain == 0 {
            continue;
        }
        let center = f64::from(frequencies.get(index).copied().unwrap_or(1000));
        let filter = match band_filter_label(index, total) {
            "bq_lowshelf" => Biquad::low_shelf(f64::from(gain), center, EQ_SHELF_Q, sample_rate),
            "bq_highshelf" => Biquad::high_shelf(f64::from(gain), center, EQ_SHELF_Q, sample_rate),
            _ => Biquad::peaking(f64::from(gain), center, EQ_PEAKING_Q, sample_rate),
        };
        total_db += filter.magnitude_db(freq_hz, sample_rate);
    }
    total_db
}

/// Peak positive magnitude (dB) of the uncompensated biquad chain across
/// the audible 20 Hz..=20 kHz spectrum (always `>= 0.0`).
pub fn eq_peak_gain_db(bands: u8, gains: &[i8], sample_rate: f64) -> f64 {
    let total = gains.len().min(usize::from(bands));
    if total == 0 || gains.iter().take(total).all(|&g| g <= 0) {
        return 0.0;
    }
    let frequencies = eq_band_frequencies_hz(bands);
    let mut peak = 0.0_f64;
    let log_min = 20.0_f64.log10();
    let log_max = 20_000.0_f64.log10();
    const SAMPLES: usize = 200;
    for step in 0..SAMPLES {
        let ratio = step as f64 / (SAMPLES - 1) as f64;
        let freq = 10.0_f64.powf(log_min + (log_max - log_min) * ratio);
        let db = eq_response_db(bands, gains, 0.0, freq, sample_rate);
        if db > peak {
            peak = db;
        }
    }
    for &center in frequencies.iter().take(total) {
        let db = eq_response_db(bands, gains, 0.0, f64::from(center), sample_rate);
        if db > peak {
            peak = db;
        }
    }
    peak
}

/// Automatic headroom attenuation (dB) needed so the combined filter-chain
/// response stays `<= 0.0 dBFS` across the audible spectrum.
pub fn auto_preamp_db(bands: u8, gains: &[i8]) -> f32 {
    let peak_48k = eq_peak_gain_db(bands, gains, EQ_SAMPLE_RATE_HZ);
    let peak_44k = eq_peak_gain_db(bands, gains, 44_100.0);
    let peak = peak_48k.max(peak_44k);
    if peak <= 0.0 {
        return 0.0;
    }
    let attenuation = -((peak * 10.0).ceil() / 10.0) as f32;
    clamp_eq_preamp_db(attenuation)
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
        assert_eq!(state.gains(), &[5, 4, 2, 1, 0, 0, 0, 0, 0, 0]);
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
        assert!(args.contains("media.class = Audio/Sink priority.session = 0"));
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
    fn gain_props_json_contains_preamp_and_every_band() {
        let mut state = EqState::new(5);
        state.apply_gains(&[6, -12, 0, 0, 0]);
        let preamp = state.effective_preamp_db();
        assert!(preamp <= -6.0);
        assert_eq!(
            state.gain_props_json(),
            format!(
                "{{ \"params\": [ \"eq_preamp:Gain\", {preamp:.1}, \"eq_0:Gain\", 6.0, \"eq_1:Gain\", -12.0, \"eq_2:Gain\", 0.0, \"eq_3:Gain\", 0.0, \"eq_4:Gain\", 0.0 ] }}"
            )
        );
    }

    #[test]
    fn filter_chain_prepends_preamp_and_uses_butterworth_shelf_q() {
        let mut state = EqState::new(5);
        state.set_band(0, 6).unwrap();
        let args = state.filter_chain_module_args(
            "lxhub_eq_sink_g_pro_x",
            "lxhub_eq_out_g_pro_x",
            "alsa_output.usb-Logitech_G_PRO_X-00.analog-stereo",
            EQ_SINK_DESCRIPTION,
        );
        assert!(args.contains("label = bq_highshelf name = eq_preamp control = { \"Freq\" = 0.0 \"Q\" = 0.7071 \"Gain\" = -6.0 }"));
        assert!(args.contains("{ output = \"eq_preamp:Out\" input = \"eq_0:In\" }"));
        assert!(args.contains("label = bq_lowshelf name = eq_0 control = { \"Freq\" = 80.0 \"Q\" = 0.7071 \"Gain\" = 6.0 }"));
        assert!(args.contains("label = bq_highshelf name = eq_4 control = { \"Freq\" = 6600.0 \"Q\" = 0.7071 \"Gain\" = 0.0 }"));
        assert!(args.contains("target.object = \"alsa_output.usb-Logitech_G_PRO_X-00.analog-stereo\""));
    }

    #[test]
    fn auto_preamp_keeps_all_presets_and_extreme_boosts_below_zero_dbfs() {
        for bands in [5u8, 10u8] {
            for preset in [EqPreset::Flat, EqPreset::Fps, EqPreset::Bass, EqPreset::Voice] {
                let gains = preset.gains(bands);
                let preamp = f64::from(auto_preamp_db(bands, &gains));
                for sample_rate in [44_100.0, 48_000.0] {
                    for step in 0..200 {
                        let freq = 20.0 * (1000.0_f64).powf(step as f64 / 199.0);
                        let db = eq_response_db(bands, &gains, preamp, freq, sample_rate);
                        assert!(
                            db <= 0.001,
                            "preset {:?} ({bands} bands) exceeded 0 dBFS at {freq:.1} Hz ({sample_rate} Hz): {db:.3} dB (preamp {preamp:.1})",
                            preset
                        );
                    }
                }
            }
        }
        // Extreme +12 dB adjacent bass boost must also stay <= 0 dBFS.
        let extreme = [12, 12, 6, 0, 0];
        let preamp = f64::from(auto_preamp_db(5, &extreme));
        assert!(preamp < -12.0, "overlapping +12 dB bands need extra headroom, got {preamp}");
        for step in 0..200 {
            let freq = 20.0 * (1000.0_f64).powf(step as f64 / 199.0);
            let db = eq_response_db(5, &extreme, preamp, freq, EQ_SAMPLE_RATE_HZ);
            assert!(db <= 0.001, "extreme boost clipped at {freq:.1} Hz: {db:.3} dB");
        }
        // Cuts-only curve needs no attenuation.
        assert_eq!(auto_preamp_db(5, &[-6, -3, 0, -2, -4]), 0.0);
    }

    #[test]
    fn manual_preamp_and_bypass_state() {
        let mut state = EqState::new(5);
        assert!(state.auto_preamp());
        assert!(state.is_bypassed());
        state.set_auto_preamp(false);
        assert_eq!(state.set_preamp_db(-4.5), -4.5);
        assert_eq!(state.effective_preamp_db(), -4.5);
        assert!(state.is_flat());
        assert!(!state.is_bypassed());
        state.set_preamp_db(0.0);
        assert!(state.is_bypassed());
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

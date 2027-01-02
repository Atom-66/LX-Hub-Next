//! Opt-in HID++ wire and operation diagnostics.
//!
//! Set the `RUST_LOG` environment variable to `debug` or `trace` (a plain
//! level or a directive such as `lxhub_hidpp=debug`) to print every raw HID++
//! report sent to or received from the device as positional hex on stderr.
//! Feature handlers add short decoded summaries for `0x2201`/`0x2202` DPI
//! traffic, `0x8100` onboard-profile traffic and button-binding writes, so a
//! physical mouse can be checked frame by frame without a USB capture device.
//!
//! Output lines have a stable, greppable shape:
//!
//! ```text
//! LX-Hub-Next [debug] hidpp TX 11 ff 0c 60 01 00 ... (feature_index=12 function=6 software_id=1 bytes=20)
//! LX-Hub-Next [debug] hidpp RX 11 ff 0c 60 01 00 ... (feature_index=12 function=6 software_id=1 bytes=20)
//! LX-Hub-Next [debug] 0x2202: getSensorDpiParameters reply raw=00 06 40 ...
//! LX-Hub-Next [debug] 0x8100: setCurrentDpiIndex(index=0) reply raw=00
//! LX-Hub-Next [debug] assign_binding: ...
//! ```

use std::sync::OnceLock;

/// Whether `RUST_LOG` asks for debug or trace output.
///
/// Accepts plain levels (`debug`, `trace`), comma-separated directives
/// (`info,lxhub_hidpp=debug`) and target filters (`lxhub_hidpp::client=trace`).
pub fn debug_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("RUST_LOG")
            .or_else(|_| std::env::var("LXHUB_DEBUG_HIDPP"))
            .ok()
            .is_some_and(|value| requests_debug(&value))
    })
}

/// Parses a `RUST_LOG`-style filter and reports whether it enables debug/trace.
pub fn requests_debug(value: &str) -> bool {
    value.split(',').any(|directive| {
        let trimmed = directive.trim();
        if trimmed.is_empty() {
            return false;
        }
        let level = match trimmed.rsplit_once('=') {
            Some((_, level)) => level.trim(),
            None => trimmed,
        };
        matches!(level.to_ascii_lowercase().as_str(), "debug" | "trace")
    })
}

/// Formats bytes as space-separated lowercase two-digit hex pairs.
pub fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;

    let mut out = String::with_capacity(bytes.len() * 3);
    for (position, byte) in bytes.iter().enumerate() {
        if position > 0 {
            out.push(' ');
        }
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// Writes a scoped diagnostic line to stderr when debug logging is enabled.
pub fn debug_line(scope: &str, message: &str) {
    if debug_enabled() {
        eprintln!("LX-Hub-Next [debug] {scope}: {message}");
    }
}

/// Logs one raw HID++ report (TX sent to the device, RX read from it).
///
/// `context` is appended verbatim, e.g. `feature_index=12 function=6
/// software_id=1 bytes=20`.
pub fn wire_frame(direction: &str, bytes: &[u8], context: &str) {
    if debug_enabled() {
        eprintln!(
            "LX-Hub-Next [debug] hidpp {direction} {} ({context})",
            hex(bytes)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_filters_enable_debug_and_trace_only() {
        assert!(requests_debug("debug"));
        assert!(requests_debug("trace"));
        assert!(requests_debug("TRACE"));
        assert!(requests_debug("lxhub_hidpp=debug"));
        assert!(requests_debug("info,lxhub_hidpp::client=trace"));
        assert!(requests_debug("lxhub_hidpp=debug,lxhub_gui=warn"));
        assert!(!requests_debug(""));
        assert!(!requests_debug("info"));
        assert!(!requests_debug("warn,lxhub_gui=info"));
        assert!(!requests_debug("lxhub_hidpp=warn"));
        assert!(!requests_debug("off"));
    }

    #[test]
    fn hex_is_positional_two_digit_lowercase() {
        assert_eq!(hex(&[0x11, 0x01, 0x07, 0x50, 0x00]), "11 01 07 50 00");
        assert_eq!(hex(&[0x00, 0xab, 0x0f]), "00 ab 0f");
        assert_eq!(hex(&[]), "");
    }
}

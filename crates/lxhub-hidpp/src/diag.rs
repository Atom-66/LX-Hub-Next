//! Lightweight debug diagnostics for HID++ traffic.
//!
//! Setting `RUST_LOG=debug` (or `trace`) makes the client print every raw
//! TX/RX report to stderr as lowercase hex, together with feature/function
//! context. This is the fastest way to verify what a physical mouse actually
//! receives and answers for `0x2201`/`0x2202` DPI and `0x8100` onboard profile
//! operations without attaching a USB sniffer.

use std::sync::OnceLock;

/// Whether `RUST_LOG` requests debug (or trace) output.
///
/// Accepts plain levels (`debug`, `trace`) and per-target directives such as
/// `lxhub_hidpp=debug,lxhub_gui=trace`.
pub fn debug_enabled() -> bool {
    static ENABLED: OnceLock<bool> = OnceLock::new();
    *ENABLED.get_or_init(|| {
        std::env::var("RUST_LOG")
            .ok()
            .is_some_and(|value| rlog_requests_debug(&value))
    })
}

fn rlog_requests_debug(value: &str) -> bool {
    value.split(',').any(|directive| {
        let level = directive
            .rsplit('=')
            .next()
            .unwrap_or(directive)
            .trim()
            .to_ascii_lowercase();
        matches!(level.as_str(), "debug" | "trace")
    })
}

/// Formats bytes as space-separated lowercase hex pairs.
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 3);
    for (index, byte) in bytes.iter().enumerate() {
        if index > 0 {
            out.push(' ');
        }
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

/// Writes one diagnostic line to stderr when debug logging is enabled.
pub fn debug_line(scope: &str, message: &str) {
    if debug_enabled() {
        eprintln!("LX-Hub-Next [debug] {scope}: {message}");
    }
}

/// Logs one raw HID++ wire frame.
pub fn wire_frame(direction: &str, bytes: &[u8]) {
    if debug_enabled() {
        eprintln!(
            "LX-Hub-Next [debug] hidpp {direction} {} ({} bytes)",
            hex(bytes),
            bytes.len()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rlog_levels_enable_debug_logging() {
        assert!(rlog_requests_debug("debug"));
        assert!(rlog_requests_debug("trace"));
        assert!(rlog_requests_debug("lxhub_hidpp=debug"));
        assert!(rlog_requests_debug("info,lxhub_hidpp::wire=trace"));
        assert!(!rlog_requests_debug("info"));
        assert!(!rlog_requests_debug("warn,lxhub_gui=info"));
        assert!(!rlog_requests_debug(""));
    }

    #[test]
    fn hex_formats_like_a_wire_dump() {
        assert_eq!(hex(&[0x11, 0x01, 0x07, 0x50, 0x00]), "11 01 07 50 00");
        assert_eq!(hex(&[]), "");
    }
}

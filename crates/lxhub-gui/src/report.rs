//! Privacy-safe diagnostics report builder.
//!
//! Only presence/availability facts are emitted: no serial numbers, no raw
//! report-descriptor bytes and no udev rule contents ever reach the report.

use std::fmt::Write as _;

use crate::messages::DeviceSnapshot;

/// HID++ features reported in diagnostics, in display order.
pub const KNOWN_FEATURES: [(u16, &str); 16] = [
    (0x0003, "DeviceFwVersion"),
    (0x0005, "DeviceName"),
    (0x1004, "UnifiedBattery"),
    (0x1b04, "ReprogControlsV4"),
    (0x2110, "SmartShift"),
    (0x2111, "SmartShiftEnhanced"),
    (0x2121, "HiResWheel"),
    (0x2201, "AdjustableDpi"),
    (0x4522, "GameMode"),
    (0x8010, "GKey"),
    (0x8020, "MKey"),
    (0x8060, "AdjustableReportRate"),
    (0x8070, "ColorLedEffects"),
    (0x8071, "RgbEffects"),
    (0x8081, "PerKeyIllumination"),
    (0x8100, "OnboardProfiles"),
];

/// One feature-availability row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureLine {
    pub id: u16,
    pub name: &'static str,
    pub present: bool,
}

/// Everything the report needs, already gathered by the worker.
pub struct ReportInput<'a> {
    pub app_version: &'a str,
    pub total_nodes: usize,
    pub hidpp_nodes: usize,
    pub registry_count: usize,
    pub device: Option<&'a DeviceSnapshot>,
    pub features: Vec<FeatureLine>,
    pub profile_sectors: Vec<u16>,
    pub onboard_format: Option<(u8, u16, u8)>,
}

fn nonempty(value: &str) -> &str {
    if value.trim().is_empty() { "-" } else { value }
}

/// Renders the diagnostics report as plain text.
pub fn build_report(input: &ReportInput) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "LX-Hub-Next diagnostics v{}", input.app_version);
    let _ = writeln!(out, "hidraw nodes discovered : {}", input.total_nodes);
    let _ = writeln!(out, "Logitech HID++ nodes    : {}", input.hidpp_nodes);
    let _ = writeln!(
        out,
        "Device descriptors      : {} loaded",
        input.registry_count
    );
    match input.device {
        Some(dev) => write_device(&mut out, dev, input),
        None => {
            let _ = writeln!(out, "Selected device         : none");
        }
    }

    let cached = input.features.iter().filter(|line| line.present).count();
    let _ = writeln!(out, "HID++ features available: {cached}");
    for line in &input.features {
        let mark = if line.present { "yes" } else { "no" };
        let _ = writeln!(out, "  {mark:<3}  0x{:04x}  {}", line.id, line.name);
    }

    out
}

fn write_device(out: &mut String, dev: &DeviceSnapshot, input: &ReportInput) {
    let caps = &dev.capabilities;
    let _ = writeln!(out, "Selected device         : {}", nonempty(&dev.path));
    let _ = writeln!(
        out,
        "Model                   : {} ({})",
        nonempty(&dev.model_id),
        nonempty(&dev.device_name)
    );
    let _ = writeln!(
        out,
        "Connection              : {}",
        nonempty(&dev.connection)
    );
    let _ = writeln!(out, "Firmware                : {}", nonempty(&dev.firmware));
    let _ = writeln!(
        out,
        "Capabilities            : rgb_zones={}, battery={}, profiles={}, buttons={}, gshift={}, smartshift={}",
        caps.rgb_zones,
        caps.has_battery,
        caps.onboard_profiles,
        caps.button_count,
        caps.has_gshift,
        caps.has_smartshift
    );
    if let Some(keyboard) = caps.keyboard() {
        let _ = writeln!(
            out,
            "Keyboard                : layout={}, per_key_rgb={}, game_mode={}, g_keys={}",
            keyboard.layout.as_str(),
            keyboard.has_per_key_rgb,
            keyboard.has_game_mode,
            keyboard.g_key_count
        );
    }
    let _ = writeln!(
        out,
        "DPI range               : {}..{} step {}",
        caps.dpi.min, caps.dpi.max, caps.dpi.step
    );
    let _ = writeln!(
        out,
        "Current DPI             : {} (stage {})",
        dev.current_dpi,
        dev.active_stage + 1
    );
    let _ = writeln!(
        out,
        "Polling rate            : {} Hz",
        dev.current_rate.as_hz()
    );
    if caps.has_battery {
        let _ = writeln!(
            out,
            "Battery                 : {}",
            nonempty(&dev.battery_text)
        );
    } else {
        let _ = writeln!(out, "Battery                 : not advertised");
    }
    let _ = writeln!(
        out,
        "Active profile          : slot {} '{}'",
        dev.active_profile_slot + 1,
        nonempty(&dev.active_profile_name)
    );
    if let Some((format, sector_size, slots)) = input.onboard_format {
        let _ = writeln!(
            out,
            "Onboard format          : format {format}, sector size {sector_size}, {slots} slot(s)"
        );
    }
    if input.profile_sectors.is_empty() {
        let _ = writeln!(out, "Profile directory       : empty/erased");
    } else {
        let list = input
            .profile_sectors
            .iter()
            .map(|sector| format!("0x{sector:04x}"))
            .collect::<Vec<_>>()
            .join(", ");
        let _ = writeln!(
            out,
            "Profile directory       : {} sector(s): {list}",
            input.profile_sectors.len()
        );
    }
    if !dev.reprog_controls.is_empty() {
        let _ = writeln!(
            out,
            "Reprogrammable controls : {} (HID++ 0x1b04)",
            dev.reprog_controls.len()
        );
        for control in &dev.reprog_controls {
            let mut state = Vec::new();
            if control.diverted {
                state.push("diverted");
            }
            if control.persistently_diverted {
                state.push("persist-diverted");
            }
            if control.raw_xy {
                state.push("raw-xy");
            }
            if control.force_raw_xy {
                state.push("force-raw-xy");
            }
            if control.raw_wheel {
                state.push("raw-wheel");
            }
            let state = if state.is_empty() {
                "idle".to_string()
            } else {
                state.join(",")
            };
            let remap = control
                .remap
                .map(|cid| format!("0x{cid:04x}"))
                .unwrap_or_else(|| "-".into());
            let _ = writeln!(
                out,
                "  CID 0x{:04x} task 0x{:04x} flags 0x{:04x} pos {} group {}/0x{:02x} state={state} remap={remap}",
                control.cid,
                control.task_id,
                control.flags,
                control.position,
                control.group,
                control.group_mask
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn input_with(snapshot: Option<&DeviceSnapshot>) -> ReportInput<'_> {
        ReportInput {
            app_version: "9.9.9",
            total_nodes: 3,
            hidpp_nodes: 1,
            registry_count: 1,
            device: snapshot,
            features: vec![FeatureLine {
                id: 0x0005,
                name: "DeviceName",
                present: true,
            }],
            profile_sectors: vec![0x0001, 0x0002],
            onboard_format: Some((4, 255, 5)),
        }
    }

    #[test]
    fn report_includes_device_facts_without_sensitive_data() {
        let mut snapshot = DeviceSnapshot {
            path: "/dev/hidraw3".into(),
            model_id: "g502x-plus".into(),
            device_name: "Logitech G502 X PLUS".into(),
            battery_text: "87% · charging".into(),
            current_dpi: 1600,
            current_rate: lxhub_core::PollingRate::Hz1000,
            active_profile_name: "FPS".into(),
            ..DeviceSnapshot::default()
        };
        snapshot.capabilities.rgb_zones = 8;
        snapshot.capabilities.button_count = 13;
        snapshot.capabilities.has_battery = true;

        let report = build_report(&input_with(Some(&snapshot)));
        assert!(report.contains("LX-Hub-Next diagnostics v9.9.9"));
        assert!(report.contains("g502x-plus (Logitech G502 X PLUS)"));
        assert!(report.contains("Current DPI             : 1600"));
        assert!(report.contains("Polling rate            : 1000 Hz"));
        assert!(report.contains("Battery                 : 87% · charging"));
        assert!(report.contains("0x0001, 0x0002"));
        assert!(report.contains("yes  0x0005  DeviceName"));
        let lowered = report.to_lowercase();
        assert!(!lowered.contains("serial"));
    }

    #[test]
    fn report_handles_no_device() {
        let report = build_report(&input_with(None));
        assert!(report.contains("Selected device         : none"));
    }
}

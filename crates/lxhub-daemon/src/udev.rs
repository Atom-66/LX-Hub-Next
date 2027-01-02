//! udev rule generation for hidraw and optional software-macro input.
//!
//! The generated `70-lx-hub.rules` grants active-seat `uaccess` (no `input`
//! group membership needed) to hidraw nodes scoped to the vendor/product ids
//! declared by the supported device descriptors (`devices/*.toml`), plus
//! optional `event*` (mouse-only) and `uinput` access for software macros.
//! Basic mouse control, DPI, lighting and button assignments use HID++ over
//! hidraw only and never require the optional event/uinput rules.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use lxhub_devices::MouseDescriptor;

/// File name installed into the system udev rules directory.
pub const RULES_FILENAME: &str = "70-lx-hub.rules";

/// Default system directory for udev rules.
pub const DEFAULT_RULES_DIR: &str = "/etc/udev/rules.d";

/// Ownership and permission defaults applied to the generated rules.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceAcl {
    pub user: String,
    pub group: String,
    pub mode: String,
}

impl DeviceAcl {
    /// Builds an ACL with the default `0660` device mode.
    pub fn new(user: impl Into<String>, group: impl Into<String>) -> Self {
        Self {
            user: user.into(),
            group: group.into(),
            mode: "0660".to_string(),
        }
    }
}

impl Default for DeviceAcl {
    /// Falls back to `root:input`, the classic hidraw ownership on Linux.
    fn default() -> Self {
        Self::new("root", "input")
    }
}

/// A single udev rule line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UdevRule {
    pub kernel: String,
    pub subsystem: String,
    /// `KERNELS=="..."` matches (glob patterns along the parent chain).
    ///
    /// Bluetooth HID devices sit behind the virtual `uhid` bus where
    /// `ATTRS{idVendor}` is absent; their HID kernel name carries the vendor
    /// in `bus:VID:PID` form (e.g. `0005:046D:B025.0001`), matched with
    /// `*:046D:*`.
    pub kernels: Vec<String>,
    /// `(key, value)` pairs rendered as `ATTRS{key}==\"value\"` matches.
    pub attrs: Vec<(String, String)>,
    /// `(key, value)` pairs rendered as `ENV{key}==\"value\"` matches.
    pub env: Vec<(String, String)>,
    pub owner: Option<String>,
    pub group: Option<String>,
    pub mode: Option<String>,
    pub tags: Vec<String>,
    /// `OPTIONS+="..."` values such as `static_node=uinput`.
    pub options: Vec<String>,
}

impl UdevRule {
    /// Renders the rule as a single udev rules file line.
    pub fn render(&self) -> String {
        let mut parts = vec![
            format!("KERNEL==\"{}\"", self.kernel),
            format!("SUBSYSTEM==\"{}\"", self.subsystem),
        ];
        for value in &self.kernels {
            parts.push(format!("KERNELS==\"{value}\""));
        }
        for (key, value) in &self.attrs {
            parts.push(format!("ATTRS{{{key}}}==\"{value}\""));
        }
        for (key, value) in &self.env {
            parts.push(format!("ENV{{{key}}}==\"{value}\""));
        }
        if let Some(owner) = &self.owner {
            parts.push(format!("OWNER=\"{owner}\""));
        }
        if let Some(group) = &self.group {
            parts.push(format!("GROUP=\"{group}\""));
        }
        if let Some(mode) = &self.mode {
            parts.push(format!("MODE=\"{mode}\""));
        }
        for tag in &self.tags {
            parts.push(format!("TAG+=\"{tag}\""));
        }
        for option in &self.options {
            parts.push(format!("OPTIONS+=\"{option}\""));
        }
        parts.join(", ")
    }
}

/// Groups the supported product ids by vendor id.
///
/// Every PID category (`usb_pids`, `wireless_pids`, `receiver_pids`) is
/// included so LIGHTSPEED receivers and Bluetooth/bolt dongles are covered.
/// The returned lists are sorted and deduplicated to keep the rules stable.
pub fn scoped_ids(devices: &[MouseDescriptor]) -> BTreeMap<u16, Vec<u16>> {
    let mut grouped: BTreeMap<u16, Vec<u16>> = BTreeMap::new();
    for device in devices {
        let pids = grouped.entry(device.vendor_id).or_default();
        for pid in device
            .usb_pids
            .iter()
            .chain(device.wireless_pids.iter())
            .chain(device.receiver_pids.iter())
        {
            pids.push(*pid);
        }
    }
    for pids in grouped.values_mut() {
        pids.sort_unstable();
        pids.dedup();
    }
    grouped
}

/// Formats a PID list as a lowercase hex udev alternation (`c539|c548`).
pub fn pid_alternation(pids: &[u16]) -> String {
    pids.iter()
        .map(|pid| format!("{pid:04x}"))
        .collect::<Vec<_>>()
        .join("|")
}

/// Bluetooth HID kernel-name pattern for a vendor id.
///
/// Bluetooth devices connected through `uhid` have no USB sysfs parent, so
/// `ATTRS{idVendor}` cannot match them. The HID kernel name is
/// `bus:VID:PID.iface` with an uppercase vendor id, matched vendor-scoped as
/// `*:046D:*`.
pub fn bluetooth_kernels_pattern(vendor: u16) -> String {
    format!("*:{vendor:04X}:*")
}

/// Builds the rule set for the given devices: hidraw rules per supported
/// vendor plus optional mouse event and uinput rules for software macros.
///
/// Every rule grants active-seat `uaccess` only; no `GROUP="input"` or manual
/// group membership is used. Basic HID++ operations only need the hidraw rule.
pub fn collect_rules(_acl: &DeviceAcl, devices: &[MouseDescriptor]) -> Vec<UdevRule> {
    let mut rules = Vec::new();
    for (vendor, pids) in scoped_ids(devices) {
        if pids.is_empty() {
            continue;
        }
        let attrs = vec![
            ("idVendor".to_string(), format!("{vendor:04x}")),
            ("idProduct".to_string(), pid_alternation(&pids)),
        ];
        rules.push(UdevRule {
            kernel: "hidraw*".to_string(),
            subsystem: "hidraw".to_string(),
            kernels: Vec::new(),
            attrs: attrs.clone(),
            env: Vec::new(),
            owner: None,
            group: None,
            mode: None,
            tags: vec!["uaccess".to_string()],
            options: Vec::new(),
        });
        let bluetooth = bluetooth_kernels_pattern(vendor);
        // Bluetooth HID (uhid virtual bus): no USB parent, so match the HID
        // kernel name vendor field instead of ATTRS{idVendor}. Without this the
        // node stays root:input and the app gets PermissionDenied without root.
        rules.push(UdevRule {
            kernel: "hidraw*".to_string(),
            subsystem: "hidraw".to_string(),
            kernels: vec![bluetooth.clone()],
            attrs: Vec::new(),
            env: Vec::new(),
            owner: None,
            group: None,
            mode: None,
            tags: vec!["uaccess".to_string()],
            options: Vec::new(),
        });
        let input_attrs = vec![
            ("id/vendor".to_string(), format!("{vendor:04x}")),
            ("id/product".to_string(), pid_alternation(&pids)),
        ];
        rules.push(UdevRule {
            kernel: "event*".to_string(),
            subsystem: "input".to_string(),
            kernels: Vec::new(),
            attrs: input_attrs.clone(),
            env: vec![("ID_INPUT_MOUSE".to_string(), "1".to_string())],
            owner: None,
            group: None,
            mode: None,
            tags: vec!["uaccess".to_string()],
            options: Vec::new(),
        });
        // G-series mice expose a separate keyboard/consumer input node for
        // onboard keyboard bindings and macro trigger markers. Grant it
        // active-seat access too so the macro listener can grab and swallow
        // the reserved marker keys emitted by the mouse firmware.
        rules.push(UdevRule {
            kernel: "event*".to_string(),
            subsystem: "input".to_string(),
            kernels: Vec::new(),
            attrs: input_attrs,
            env: vec![("ID_INPUT_KEYBOARD".to_string(), "1".to_string())],
            owner: None,
            group: None,
            mode: None,
            tags: vec!["uaccess".to_string()],
            options: Vec::new(),
        });
        // Bluetooth event* nodes hang off the uhid virtual bus (no seat), so
        // logind never tags them; grant uaccess to the mouse pointer node and
        // to the keyboard/consumer node carrying macro trigger markers.
        rules.push(UdevRule {
            kernel: "event*".to_string(),
            subsystem: "input".to_string(),
            kernels: vec![bluetooth.clone()],
            attrs: Vec::new(),
            env: vec![("ID_INPUT_MOUSE".to_string(), "1".to_string())],
            owner: None,
            group: None,
            mode: None,
            tags: vec!["uaccess".to_string()],
            options: Vec::new(),
        });
        rules.push(UdevRule {
            kernel: "event*".to_string(),
            subsystem: "input".to_string(),
            kernels: vec![bluetooth],
            attrs: Vec::new(),
            env: vec![("ID_INPUT_KEYBOARD".to_string(), "1".to_string())],
            owner: None,
            group: None,
            mode: None,
            tags: vec!["uaccess".to_string()],
            options: Vec::new(),
        });
    }

    // Optional software-macro backend: uaccess only, node present at boot so
    // on-demand listener/playback does not require manual group setup.
    rules.push(UdevRule {
        kernel: "uinput".to_string(),
        subsystem: "misc".to_string(),
        kernels: Vec::new(),
        attrs: Vec::new(),
        env: Vec::new(),
        owner: None,
        group: None,
        mode: None,
        tags: vec!["uaccess".to_string()],
        options: vec!["static_node=uinput".to_string()],
    });

    rules
}

/// Renders the complete `70-lx-hub.rules` file contents.
pub fn render_rules(acl: &DeviceAcl, devices: &[MouseDescriptor]) -> String {
    let mut out = String::new();
    out.push_str("# LX-Hub-Next device permissions — generated file, do not edit.\n");
    out.push_str("# hidraw is required for all HID++ features; event*/uinput are optional software-macro support.\n");
    out.push_str("# Grants active-seat uaccess only (systemd-logind); no input group membership is required.\n");
    out.push_str("# Scoped strictly to the supported vendor/product ids from devices/*.toml.\n");
    out.push_str("# USB matches ATTRS{idVendor}/idProduct; Bluetooth (uhid bus, no USB parent) matches\n");
    out.push_str("# the HID kernel name vendor field KERNELS==\"*:046D:*\" (vendor-scoped).\n");
    for rule in collect_rules(acl, devices) {
        out.push_str(&rule.render());
        out.push('\n');
    }
    out
}

/// Writes `70-lx-hub.rules` into `dir`, creating the directory if needed.
pub fn write_rules(
    dir: &Path,
    acl: &DeviceAcl,
    devices: &[MouseDescriptor],
) -> std::io::Result<PathBuf> {
    fs::create_dir_all(dir)?;
    let path = dir.join(RULES_FILENAME);
    fs::write(&path, render_rules(acl, devices))?;
    Ok(path)
}

/// Default install path of the generated rules file.
pub fn default_rules_path() -> PathBuf {
    PathBuf::from(DEFAULT_RULES_DIR).join(RULES_FILENAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(id: &str, vendor: u16, usb: &[u16], receiver: &[u16]) -> MouseDescriptor {
        let json = format!(
            r#"{{"id":"{id}","name":"Test Mouse","vendor_id":{vendor},
                "button_count":6,"onboard_profiles":1,
                "dpi":{{"min":100,"max":3200,"step":100}},"polling_rates":[1000]}}"#
        );
        let mut descriptor: MouseDescriptor = serde_json::from_str(&json).expect("descriptor");
        descriptor.usb_pids = usb.to_vec();
        descriptor.receiver_pids = receiver.to_vec();
        descriptor
    }

    #[test]
    fn default_acl_and_filename() {
        let acl = DeviceAcl::default();
        assert_eq!(acl.user, "root");
        assert_eq!(acl.group, "input");
        assert_eq!(acl.mode, "0660");
        assert_eq!(RULES_FILENAME, "70-lx-hub.rules");
        assert_eq!(
            default_rules_path(),
            PathBuf::from("/etc/udev/rules.d/70-lx-hub.rules")
        );
    }

    #[test]
    fn scoped_ids_groups_sorts_and_dedups() {
        let devices = vec![
            device("g502", 0x046d, &[0xc548], &[0xc539]),
            device("g502x", 0x046d, &[0xc099, 0xc548], &[]),
            device("other", 0x1234, &[0x0001], &[]),
        ];
        let grouped = scoped_ids(&devices);
        assert_eq!(grouped.get(&0x046d), Some(&vec![0xc099, 0xc539, 0xc548]));
        assert_eq!(grouped.get(&0x1234), Some(&vec![0x0001]));
        assert_eq!(pid_alternation(&[0xc099, 0xc548]), "c099|c548");
    }

    #[test]
    fn rules_are_scoped_to_supported_vendor_and_product_ids() {
        let devices = vec![
            device("g502", 0x046d, &[0xc548], &[0xc539]),
            device("g502x", 0x046d, &[0xc099], &[]),
        ];
        let acl = DeviceAcl::new("atom", "input");
        let rules = collect_rules(&acl, &devices);
        assert_eq!(rules.len(), 7);

        let hidraw = &rules[0];
        assert_eq!(hidraw.kernel, "hidraw*");
        assert_eq!(hidraw.subsystem, "hidraw");
        assert!(hidraw.kernels.is_empty());
        assert_eq!(
            hidraw.attrs,
            vec![
                ("idVendor".to_string(), "046d".to_string()),
                ("idProduct".to_string(), "c099|c539|c548".to_string()),
            ]
        );
        assert!(hidraw.owner.is_none());
        assert!(hidraw.group.is_none());
        assert!(hidraw.mode.is_none());
        assert_eq!(hidraw.tags, vec!["uaccess".to_string()]);

        // Bluetooth variants: vendor-scoped KERNELS match (uhid has no USB
        // parent), still uaccess only and no GROUP/MODE/OWNER assignment.
        let bluetooth = ["*:046D:*".to_string()];
        let bt_hidraw = &rules[1];
        assert_eq!(bt_hidraw.kernel, "hidraw*");
        assert_eq!(bt_hidraw.subsystem, "hidraw");
        assert_eq!(bt_hidraw.kernels, bluetooth);
        assert!(bt_hidraw.attrs.is_empty());
        assert!(bt_hidraw.group.is_none());
        assert_eq!(bt_hidraw.tags, vec!["uaccess".to_string()]);

        let input = &rules[2];
        assert_eq!(input.kernel, "event*");
        assert_eq!(input.subsystem, "input");
        assert!(input.kernels.is_empty());
        assert_eq!(
            input.attrs,
            vec![
                ("id/vendor".to_string(), "046d".to_string()),
                ("id/product".to_string(), "c099|c539|c548".to_string()),
            ]
        );
        assert_eq!(
            input.env,
            vec![("ID_INPUT_MOUSE".to_string(), "1".to_string())]
        );
        assert!(input.group.is_none());
        assert_eq!(input.tags, vec!["uaccess".to_string()]);

        let keyboard = &rules[3];
        assert_eq!(keyboard.kernel, "event*");
        assert_eq!(keyboard.subsystem, "input");
        assert!(keyboard.kernels.is_empty());
        assert_eq!(keyboard.attrs, input.attrs);
        assert_eq!(
            keyboard.env,
            vec![("ID_INPUT_KEYBOARD".to_string(), "1".to_string())]
        );
        assert!(keyboard.group.is_none());
        assert_eq!(keyboard.tags, vec!["uaccess".to_string()]);

        let bt_mouse = &rules[4];
        assert_eq!(bt_mouse.kernel, "event*");
        assert_eq!(bt_mouse.subsystem, "input");
        assert_eq!(bt_mouse.kernels, bluetooth);
        assert!(bt_mouse.attrs.is_empty());
        assert_eq!(
            bt_mouse.env,
            vec![("ID_INPUT_MOUSE".to_string(), "1".to_string())]
        );
        assert!(bt_mouse.group.is_none());
        assert_eq!(bt_mouse.tags, vec!["uaccess".to_string()]);

        let bt_keyboard = &rules[5];
        assert_eq!(bt_keyboard.kernel, "event*");
        assert_eq!(bt_keyboard.subsystem, "input");
        assert_eq!(bt_keyboard.kernels, bluetooth);
        assert!(bt_keyboard.attrs.is_empty());
        assert_eq!(
            bt_keyboard.env,
            vec![("ID_INPUT_KEYBOARD".to_string(), "1".to_string())]
        );
        assert!(bt_keyboard.group.is_none());
        assert_eq!(bt_keyboard.tags, vec!["uaccess".to_string()]);

        let uinput = &rules[6];
        assert_eq!(uinput.kernel, "uinput");
        assert_eq!(uinput.subsystem, "misc");
        assert!(uinput.attrs.is_empty());
        assert!(uinput.group.is_none());
        assert_eq!(uinput.tags, vec!["uaccess".to_string()]);
        assert_eq!(uinput.options, vec!["static_node=uinput".to_string()]);

        let text = render_rules(&acl, &devices);
        assert!(text.contains(
            "KERNEL==\"hidraw*\", SUBSYSTEM==\"hidraw\", ATTRS{idVendor}==\"046d\", \
             ATTRS{idProduct}==\"c099|c539|c548\", TAG+=\"uaccess\""
        ));
        assert!(text.contains(
            "KERNEL==\"event*\", SUBSYSTEM==\"input\", ATTRS{id/vendor}==\"046d\", \
             ATTRS{id/product}==\"c099|c539|c548\", ENV{ID_INPUT_MOUSE}==\"1\", TAG+=\"uaccess\""
        ));
        assert!(text.contains(
            "KERNEL==\"event*\", SUBSYSTEM==\"input\", ATTRS{id/vendor}==\"046d\", \
             ATTRS{id/product}==\"c099|c539|c548\", ENV{ID_INPUT_KEYBOARD}==\"1\", TAG+=\"uaccess\""
        ));
        for (kernel, env) in [
            ("hidraw*", None),
            ("event*", Some("ID_INPUT_MOUSE")),
            ("event*", Some("ID_INPUT_KEYBOARD")),
        ] {
            let mut line = format!(
                "KERNEL==\"{kernel}\", SUBSYSTEM==\"{}\", KERNELS==\"*:046D:*\"",
                if kernel == "hidraw*" { "hidraw" } else { "input" }
            );
            if let Some(env) = env {
                line.push_str(&format!(", ENV{{{env}}}==\"1\""));
            }
            line.push_str(", TAG+=\"uaccess\"");
            assert!(text.contains(&line), "missing Bluetooth rule: {line}");
        }
        assert!(text.contains(
            "KERNEL==\"uinput\", SUBSYSTEM==\"misc\", TAG+=\"uaccess\", OPTIONS+=\"static_node=uinput\""
        ));
        assert!(!text.contains("GROUP="));
        assert!(!text.contains("MODE="));
        assert!(!text.contains("OWNER="));
        // No catch-all hidraw/input rule without VID/PID matching.
        assert!(!text.contains("KERNEL==\"hidraw*\", SUBSYSTEM==\"hidraw\", TAG+=\"uaccess\""));
        assert!(!text.contains("KERNEL==\"event*\", SUBSYSTEM==\"input\", ENV{ID_INPUT_MOUSE}==\"1\", TAG+=\"uaccess\""));
        assert!(!text.contains("KERNEL==\"event*\", SUBSYSTEM==\"input\", ENV{ID_INPUT_KEYBOARD}==\"1\", TAG+=\"uaccess\""));
        // Bluetooth rules are vendor-scoped only: no pattern for another vendor.
        assert_eq!(bluetooth_kernels_pattern(0x046d), "*:046D:*");
    }

    #[test]
    fn empty_device_list_has_no_hidraw_rule() {
        let acl = DeviceAcl::default();
        let rules = collect_rules(&acl, &[]);
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].kernel, "uinput");
        assert!(!render_rules(&acl, &[]).contains("KERNEL==\"hidraw*\""));
        assert!(!render_rules(&acl, &[]).contains("KERNEL==\"event*\""));

    }

    #[test]
    fn write_rules_creates_the_file_in_the_target_dir() {
        let dir = std::env::temp_dir().join(format!("lxhub-udev-{}", std::process::id()));
        let devices = vec![device("g502", 0x046d, &[0xc548], &[])];
        let path = write_rules(&dir, &DeviceAcl::new("root", "input"), &devices).unwrap();
        assert_eq!(path.file_name().unwrap(), RULES_FILENAME);
        let written = fs::read_to_string(&path).unwrap();
        assert!(written.contains("ATTRS{idProduct}==\"c548\""));
        assert!(written.contains("KERNELS==\"*:046D:*\""));
        let _ = fs::remove_dir_all(&dir);
    }
}

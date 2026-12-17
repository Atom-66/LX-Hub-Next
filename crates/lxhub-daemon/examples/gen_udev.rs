//! Regenerates the checked-in `udev/70-lx-hub.rules` from the device descriptors.
//!
//! Usage (from the repository root):
//! ```text
//! cargo run -p lxhub-daemon --example gen_udev
//! ```
//!
//! The default target is the repository `udev/` directory; pass an alternate
//! directory as the first argument to write elsewhere.

use std::path::{Path, PathBuf};

use lxhub_daemon::{DeviceAcl, write_rules};
use lxhub_devices::DeviceRegistry;

fn main() {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = manifest.join("../../devices");
    let target = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest.join("../../udev"));

    // Mirror `DeviceRegistry::load_default()` (devices/ + devices/audio/ +
    // devices/keyboards/) while ignoring the LXHUB_DEVICES_DIR override so the
    // checked-in file is always generated from this repository's descriptors.
    let mut registry = DeviceRegistry::load_dir(&root).expect("load devices/ descriptors");
    registry
        .extend_from_dir(root.join("audio"))
        .expect("load devices/audio/ descriptors");
    registry
        .extend_from_dir(root.join("keyboards"))
        .expect("load devices/keyboards/ descriptors");

    let path = write_rules(&target, &DeviceAcl::default(), registry.devices())
        .expect("write udev rules");
    println!(
        "Wrote udev rules for {} device(s) to {}",
        registry.devices().len(),
        path.display()
    );
}

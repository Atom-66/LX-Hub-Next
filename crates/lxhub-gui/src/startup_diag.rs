//! Read-only startup diagnostics for physical Logitech devices.
//!
//! Run with `lxhub-gui --diagnose-device`. This path never opens the GUI,
//! never writes device RAM or on-board profiles, and never touches user
//! settings. It is intended to be attached to hardware bug reports so physical
//! probes are clearly separated from demo/Xvfb simulations.

use lxhub_devices::DeviceRegistry;
use lxhub_hidpp::{LOGITECH_VID, discover_devices};

use crate::actions::action_label;
use crate::session::Session;
use crate::worker::collect_device_entries;

pub fn run() -> i32 {
    println!(
        "LX-Hub-Next startup diagnostics v{}",
        env!("CARGO_PKG_VERSION")
    );
    println!("Mode: read-only physical hardware probe (no device or settings writes)");
    println!("Simulation note: demo/Xvfb runs are not evidence of physical device behavior.");

    let registry = match DeviceRegistry::load_default() {
        Ok(registry) => registry,
        Err(err) => {
            println!("Device registry error: {err}");
            return 2;
        }
    };
    println!("Device descriptors    : {} loaded", registry.len());
    let discovered = discover_devices();
    let logitech_nodes = discovered
        .iter()
        .filter(|node| node.vendor_id == LOGITECH_VID)
        .count();
    let entries = collect_device_entries(discovered, Some(&registry));
    println!("Logitech hidraw nodes : {logitech_nodes}");
    println!("Candidate devices     : {}", entries.len());
    if entries.is_empty() {
        println!(
            "No Logitech candidates found. Check the cable/receiver and re-run; the GUI also retries automatically."
        );
        return 1;
    }

    let mut opened = 0usize;
    for (index, entry) in entries.iter().enumerate() {
        println!("\n[{}] {}", index + 1, entry.path);
        println!("  discovery label : {}", entry.label);
        println!(
            "  accessible      : {}",
            if entry.accessible { "yes" } else { "no" }
        );
        println!(
            "  supported       : {}",
            if entry.supported { "yes" } else { "no" }
        );
        if !entry.accessible {
            println!(
                "  hint            : reopen the LX-Hub-Next package to install its udev rule (active-seat uaccess), then disconnect/reconnect the mouse; settings are untouched"
            );
            continue;
        }

        match Session::open(&entry.path, Some(&registry)) {
            Ok(session) => {
                opened += 1;
                let snapshot = &session.snapshot;
                println!(
                    "  model           : {} ({})",
                    snapshot.model_name, snapshot.model_id
                );
                println!("  device name     : {}", snapshot.device_name);
                println!(
                    "  connection      : {}",
                    if snapshot.connection.trim().is_empty() {
                        "wired"
                    } else {
                        snapshot.connection.as_str()
                    }
                );
                println!("  firmware        : {}", snapshot.firmware);
                println!(
                    "  state           : DPI {} | polling {} Hz | profile slot {} ({})",
                    snapshot.current_dpi,
                    snapshot.current_rate.as_hz(),
                    snapshot.active_profile_slot + 1,
                    snapshot.active_profile_name
                );
                println!(
                    "  physical buttons: {} descriptor definitions, {} assignments in active profile",
                    snapshot.button_defs.len(),
                    snapshot.buttons.len()
                );
                if snapshot.button_defs.is_empty() {
                    println!("  button labels   : MISSING in device descriptor");
                }
                for def in &snapshot.button_defs {
                    let action = snapshot
                        .buttons
                        .iter()
                        .find(|assignment| assignment.button == def.button)
                        .map(|assignment| action_label(&assignment.action))
                        .unwrap_or_else(|| "Unassigned".to_string());
                    println!("    {:>2}. {} -> {}", def.button, def.label, action);
                }

                let runtime_visual = registry
                    .get(&snapshot.model_id)
                    .is_some_and(crate::assets::has_runtime_visual);
                let effective = registry
                    .get(&snapshot.model_id)
                    .and_then(crate::assets::effective_visual);
                if runtime_visual {
                    println!("  visual          : G HUB runtime asset cache loaded");
                } else if effective.as_ref().is_some_and(|visual| visual.has_photo()) {
                    println!("  visual          : bundled photo fallback (no cached G HUB pack)");
                } else {
                    println!(
                        "  visual          : Visual asset pending (no cached G HUB pack or bundled photo)"
                    );
                }
                if let Some(visual) = effective {
                    println!(
                        "  hotspots        : {} front + {} side ({} marker legend badges)",
                        visual.spots.len(),
                        visual.side_spots.len(),
                        visual
                            .spots
                            .iter()
                            .filter(|spot| spot.badge.is_some())
                            .count()
                    );
                }
            }
            Err(err) => println!("  open failed     : {err}"),
        }
    }

    println!(
        "\nOpened {opened}/{} candidate(s). No on-board profile or configuration was written.",
        entries.len()
    );
    if opened == 0 {
        println!(
            "Next: check hidraw permissions/receiver pairing, then re-run. The GUI worker also retries discovery automatically."
        );
        return 1;
    }
    0
}

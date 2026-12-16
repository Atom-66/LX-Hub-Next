//! Manual D-Bus smoke test for [`DbusService`].
//!
//! Requires a reachable session bus (`DBUS_SESSION_BUS_ADDRESS`). Spawns the
//! service on a private bus name, calls `GetActiveProfile` and `GetSnapshot`
//! from a separate connection and prints the replies.
//!
//! ```text
//! eval "$(dbus-daemon --session --fork --print-address=1 --print-pid=1 | \
//!     awk 'NR==1{print "export DBUS_SESSION_BUS_ADDRESS="$0} NR==2{print "export DBUS_PID="$0}')"
//! cargo run -p lxhub-daemon --example dbus_smoke
//! kill "$DBUS_PID"
//! ```

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dbus::Message;
use dbus::ffidisp::Connection;
use lxhub_daemon::config::DaemonConfig;
use lxhub_daemon::daemon::Daemon;
use lxhub_daemon::dbus::{INTERFACE, OBJECT_PATH, run_service};
use lxhub_devices::DeviceRegistry;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let daemon = Arc::new(Mutex::new(Daemon::new(
        DeviceRegistry::new(),
        DaemonConfig::default(),
    )));
    let bus_name = "pl.atomicmc.lxhub.SmokeTest";

    let stop = Arc::new(AtomicBool::new(false));
    let serve_stop = Arc::clone(&stop);
    let serve_daemon = Arc::clone(&daemon);
    let server = std::thread::spawn(move || {
        if let Err(e) = run_service(bus_name, serve_daemon, serve_stop) {
            eprintln!("dbus service stopped: {e}");
        }
    });

    let client = Connection::new_session()?;
    // Wait for the service thread to claim the bus name.
    for _ in 0..40 {
        let probe = Message::new_method_call(
            "org.freedesktop.DBus",
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "NameHasOwner",
        )?;
        let probe = probe.append1(bus_name);
        let owned: bool = client
            .send_with_reply_and_block(probe, 2000)
            .ok()
            .and_then(|reply| reply.get1::<bool>())
            .unwrap_or(false);
        if owned {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    for member in ["GetActiveProfile", "GetSnapshot"] {
        let msg = Message::new_method_call(bus_name, OBJECT_PATH, INTERFACE, member)?;
        match client.send_with_reply_and_block(msg, 2000) {
            Ok(reply) => println!("{member} -> {:?}", reply.get1::<String>()),
            Err(e) => println!("{member} failed: {e}"),
        }
    }

    stop.store(true, Ordering::SeqCst);
    server.join().expect("server thread");
    Ok(())
}

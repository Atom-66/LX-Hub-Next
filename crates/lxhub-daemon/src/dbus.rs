//! Optional D-Bus IPC service exposing the daemon context to other processes.
//!
//! Uses the `ffidisp` connection so incoming method calls can be dispatched on
//! a plain thread without an async runtime. The service is opt-in through
//! [`crate::config::DbusConfig`].

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use dbus::ffidisp::Connection;
use dbus::{Message, MessageType};

use crate::daemon::Daemon;
use crate::error::{DaemonError, Result};
use crate::lighting::LiveEffect;

/// Object path the service is registered at.
pub const OBJECT_PATH: &str = "/pl/atomicmc/lxhub/Context";

/// Interface implemented by the service.
pub const INTERFACE: &str = "pl.atomicmc.lxhub.Context";

const INTROSPECTION_XML: &str = r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
  <interface name="pl.atomicmc.lxhub.Context">
    <method name="GetSnapshot"><arg type="s" direction="out"/></method>
    <method name="GetActiveProfile"><arg type="s" direction="out"/></method>
    <method name="SetActiveProfile"><arg type="u" direction="in"/><arg type="s" direction="out"/></method>
    <method name="SetEffect"><arg type="s" direction="in"/><arg type="s" direction="out"/></method>
    <method name="RunMacro"><arg type="s" direction="in"/><arg type="s" direction="out"/></method>
    <signal name="StateChanged"><arg type="s"/></signal>
  </interface>
</node>"#;

fn ok_json() -> String {
    r#"{"ok":true}"#.to_string()
}

fn error_json(message: &str) -> String {
    serde_json::json!({ "ok": false, "error": message }).to_string()
}

fn get_snapshot(daemon: &Arc<Mutex<Daemon>>) -> String {
    let Ok(guard) = daemon.lock() else {
        return error_json("state lock poisoned");
    };
    match guard.context().to_json() {
        Ok(json) => json,
        Err(e) => error_json(&e.to_string()),
    }
}

fn get_active_profile(daemon: &Arc<Mutex<Daemon>>) -> String {
    let Ok(guard) = daemon.lock() else {
        return error_json("state lock poisoned");
    };
    serde_json::json!({ "active_profile": guard.context().active_profile() }).to_string()
}

fn set_active_profile(daemon: &Arc<Mutex<Daemon>>, slot: Option<u32>) -> String {
    let Some(slot) = slot else {
        return error_json("missing profile slot");
    };
    let Ok(slot) = u8::try_from(slot) else {
        return error_json("profile slot out of range");
    };
    let Ok(mut guard) = daemon.lock() else {
        return error_json("state lock poisoned");
    };
    if !guard.accepts_profile_slot(slot) {
        return error_json(&format!("no device exposes profile slot {slot}"));
    }
    guard.set_active_profile(slot);
    ok_json()
}

fn set_effect(daemon: &Arc<Mutex<Daemon>>, raw: Option<String>) -> String {
    let Some(raw) = raw else {
        return error_json("missing effect");
    };
    let effect: LiveEffect = match serde_json::from_str(&raw) {
        Ok(effect) => effect,
        Err(e) => return error_json(&format!("invalid effect: {e}")),
    };
    let Ok(mut guard) = daemon.lock() else {
        return error_json("state lock poisoned");
    };
    guard.set_effect(effect);
    ok_json()
}

fn run_macro(daemon: &Arc<Mutex<Daemon>>, id: Option<String>) -> String {
    let Some(id) = id else {
        return error_json("missing macro id");
    };
    let Ok(mut guard) = daemon.lock() else {
        return error_json("state lock poisoned");
    };
    match guard.plan_macro(&id) {
        Ok(steps) => serde_json::json!({ "ok": true, "steps": steps.len() }).to_string(),
        Err(e) => error_json(&e.to_string()),
    }
}

/// Handles a single D-Bus method call against the shared daemon state.
///
/// Returns the reply message to send, or `None` when the message is not for
/// this service (or is not a method call).
pub fn dispatch_call(daemon: &Arc<Mutex<Daemon>>, msg: &Message) -> Option<Message> {
    if msg.msg_type() != MessageType::MethodCall {
        return None;
    }
    let iface_owned = msg.interface();
    let iface = iface_owned.as_deref().unwrap_or(INTERFACE);
    let member_owned = msg.member();
    let member = member_owned.as_deref().unwrap_or("");

    if iface == "org.freedesktop.DBus.Introspectable" && member == "Introspect" {
        return Some(msg.method_return().append1(INTROSPECTION_XML));
    }
    if iface != INTERFACE {
        return None;
    }

    let reply = match member {
        "GetSnapshot" => get_snapshot(daemon),
        "GetActiveProfile" => get_active_profile(daemon),
        "SetActiveProfile" => set_active_profile(daemon, msg.get1::<u32>()),
        "SetEffect" => set_effect(daemon, msg.get1::<String>()),
        "RunMacro" => run_macro(daemon, msg.get1::<String>()),
        _ => error_json(&format!("unknown method `{member}`")),
    };
    Some(msg.method_return().append1(reply))
}

/// Claims `name` on the bus using `org.freedesktop.DBus.RequestName`.
fn claim_name(conn: &Connection, name: &str) -> Result<()> {
    let msg = Message::new_method_call(
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "RequestName",
    )
    .map_err(DaemonError::Dbus)?;
    let msg = msg.append1(name).append1(0u32);
    let reply = conn
        .send_with_reply_and_block(msg, 2000)
        .map_err(|e| DaemonError::Dbus(e.to_string()))?;
    let code: u32 = reply.get1().unwrap_or(0);
    match code {
        1 | 4 => Ok(()),
        other => Err(DaemonError::Dbus(format!(
            "RequestName `{name}` returned code {other}"
        ))),
    }
}

/// D-Bus IPC service exposing the daemon context.
pub struct DbusService {
    conn: Connection,
    daemon: Arc<Mutex<Daemon>>,
    bus_name: String,
}

impl DbusService {
    /// Connects to the session bus, claims `bus_name` and registers the
    /// object path used by the IPC interface.
    pub fn connect(bus_name: impl Into<String>, daemon: Arc<Mutex<Daemon>>) -> Result<Self> {
        let conn = Connection::new_session().map_err(|e| DaemonError::Dbus(e.to_string()))?;
        let bus_name = bus_name.into();
        claim_name(&conn, &bus_name)?;
        conn.register_object_path(OBJECT_PATH)
            .map_err(|e| DaemonError::Dbus(e.to_string()))?;
        Ok(Self {
            conn,
            daemon,
            bus_name,
        })
    }

    /// The bus name this service claims.
    pub fn bus_name(&self) -> &str {
        &self.bus_name
    }

    /// Emits `StateChanged` carrying the current context snapshot as JSON.
    pub fn emit_state_changed(&self) -> Result<()> {
        let json = {
            let guard = self
                .daemon
                .lock()
                .map_err(|_| DaemonError::Dbus("state lock poisoned".into()))?;
            guard.context().to_json()?
        };
        let signal = Message::new_signal(OBJECT_PATH, INTERFACE, "StateChanged")
            .map_err(DaemonError::Dbus)?;
        let signal = signal.append1(json);
        self.conn
            .send(signal)
            .map_err(|_| DaemonError::Dbus("sending StateChanged failed".into()))?;
        Ok(())
    }

    /// Serves incoming method calls until `stop` is set.
    ///
    /// The underlying `ffidisp` connection is `!Send`, so this must run on the
    /// thread that created the service; spawn a thread and call
    /// [`run_service`] instead to keep the connection thread-local.
    pub fn serve(self, stop: Arc<AtomicBool>) {
        while !stop.load(Ordering::SeqCst) {
            for msg in self.conn.incoming(200) {
                if msg.msg_type() == MessageType::MethodCall
                    && let Some(reply) = dispatch_call(&self.daemon, &msg)
                {
                    let _ = self.conn.send(reply);
                }
                if stop.load(Ordering::SeqCst) {
                    return;
                }
            }
        }
    }
}

/// Connects to the session bus and serves the IPC interface until `stop`.
///
/// Because `dbus::ffidisp::Connection` is `!Send`, call this inside the thread
/// that should own the connection:
///
/// ```no_run
/// # use std::sync::atomic::AtomicBool;
/// # use std::sync::{Arc, Mutex};
/// # use lxhub_daemon::daemon::Daemon;
/// # use lxhub_daemon::config::DaemonConfig;
/// # use lxhub_devices::DeviceRegistry;
/// let daemon = Arc::new(Mutex::new(Daemon::new(
///     DeviceRegistry::new(),
///     DaemonConfig::default(),
/// )));
/// let stop = Arc::new(AtomicBool::new(false));
/// let handle = std::thread::spawn({
///     let daemon = Arc::clone(&daemon);
///     let stop = Arc::clone(&stop);
///     move || {
///         let _ = lxhub_daemon::dbus::run_service("pl.atomicmc.lxhub", daemon, stop);
///     }
/// });
/// ```
pub fn run_service(
    bus_name: impl Into<String>,
    daemon: Arc<Mutex<Daemon>>,
    stop: Arc<AtomicBool>,
) -> Result<()> {
    let service = DbusService::connect(bus_name, daemon)?;
    service.serve(stop);
    Ok(())
}

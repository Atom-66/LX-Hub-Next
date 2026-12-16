//! Integration tests for the D-Bus IPC dispatcher.

use std::sync::{Arc, Mutex};

use dbus::Message;
use lxhub_core::{ButtonAction, Macro, MacroEvent, MouseAction, RgbColor};
use lxhub_daemon::daemon::Daemon;
use lxhub_daemon::dbus::{INTERFACE, OBJECT_PATH, dispatch_call};
use lxhub_daemon::{DaemonConfig, LiveEffect};
use lxhub_devices::{DeviceRegistry, MouseDescriptor};

const CALL: &str = "pl.atomicmc.lxhub.Test";

fn daemon_arc() -> Arc<Mutex<Daemon>> {
    let json = r#"{
        "id": "test-mouse",
        "name": "Test Mouse",
        "vendor_id": 1133,
        "usb_pids": [1],
        "button_count": 6,
        "onboard_profiles": 4,
        "dpi": { "min": 100, "max": 3200, "step": 100 },
        "polling_rates": [1000]
    }"#;
    let descriptor: MouseDescriptor = serde_json::from_str(json).unwrap();
    let mut registry = DeviceRegistry::new();
    registry.insert(descriptor).unwrap();
    let config = DaemonConfig {
        macros: vec![Macro {
            id: "tap".into(),
            name: "Tap".into(),
            events: vec![MacroEvent {
                action: ButtonAction::Mouse(MouseAction::Left),
                delay_ms: 0,
            }],
        }],
        ..DaemonConfig::default()
    };
    Arc::new(Mutex::new(Daemon::new(registry, config)))
}

/// Builds a method call for this interface. Incoming bus messages always
/// carry a serial; libdbus needs one to attach a reply serial.
fn request(member: &str) -> Message {
    let mut msg = Message::new_method_call(CALL, OBJECT_PATH, INTERFACE, member).unwrap();
    msg.set_serial(1);
    msg
}

fn call(arc: &Arc<Mutex<Daemon>>, member: &str) -> Message {
    dispatch_call(arc, &request(member)).expect("dispatch returns a reply")
}

fn reply_string(reply: &Message) -> String {
    reply.get1::<String>().expect("string reply payload")
}

fn call_with_text(arc: &Arc<Mutex<Daemon>>, member: &str, arg: &str) -> String {
    let msg = request(member).append1(arg);
    reply_string(&dispatch_call(arc, &msg).unwrap())
}

#[test]
fn interface_is_namespaced_under_the_app_id() {
    assert_eq!(INTERFACE, format!("{}.Context", lxhub_core::APP_ID));
    assert!(OBJECT_PATH.starts_with('/'));
}

#[test]
fn introspect_lists_the_interface() {
    let arc = daemon_arc();
    let mut msg = Message::new_method_call(
        CALL,
        OBJECT_PATH,
        "org.freedesktop.DBus.Introspectable",
        "Introspect",
    )
    .unwrap();
    msg.set_serial(1);
    let reply = dispatch_call(&arc, &msg).unwrap();
    let xml = reply_string(&reply);
    assert!(xml.contains(&format!("<interface name=\"{INTERFACE}\">")));
    assert!(xml.contains("name=\"GetSnapshot\""));
}

#[test]
fn snapshot_and_active_profile_report_state() {
    let arc = daemon_arc();
    let profile = reply_string(&call(&arc, "GetActiveProfile"));
    assert!(profile.contains("\"active_profile\":0"));
    let snapshot = reply_string(&call(&arc, "GetSnapshot"));
    assert!(snapshot.contains("\"active_profile\":0"));
    assert!(snapshot.contains("\"off\""));
}

#[test]
fn set_active_profile_validates_slots() {
    let arc = daemon_arc();
    let msg = request("SetActiveProfile").append1(2u32);
    assert_eq!(
        reply_string(&dispatch_call(&arc, &msg).unwrap()),
        r#"{"ok":true}"#
    );
    assert_eq!(arc.lock().unwrap().context().active_profile(), 2);

    let msg = request("SetActiveProfile").append1(9u32);
    let reply = reply_string(&dispatch_call(&arc, &msg).unwrap());
    assert!(reply.contains("no device exposes profile slot 9"));
    assert_eq!(arc.lock().unwrap().context().active_profile(), 2);

    let missing = reply_string(&call(&arc, "SetActiveProfile"));
    assert!(missing.contains("missing profile slot"));
}

#[test]
fn set_effect_parses_json() {
    let arc = daemon_arc();
    let effect = LiveEffect::Static(RgbColor::new(1, 2, 3));
    let payload = serde_json::to_string(&effect).unwrap();
    let reply = call_with_text(&arc, "SetEffect", &payload);
    assert_eq!(reply, r#"{"ok":true}"#);
    assert_eq!(arc.lock().unwrap().context().effect(), effect);

    let bad = call_with_text(&arc, "SetEffect", "not json");
    assert!(bad.contains("invalid effect"));
    assert_eq!(arc.lock().unwrap().context().effect(), effect);
}

#[test]
fn run_macro_plans_and_reports_steps() {
    let arc = daemon_arc();
    let ok = call_with_text(&arc, "RunMacro", "tap");
    assert!(ok.contains("\"steps\":1"));
    assert_eq!(arc.lock().unwrap().context().last_macro(), Some("tap"));

    let missing = call_with_text(&arc, "RunMacro", "nope");
    assert!(
        missing.contains("unknown macro"),
        "unexpected reply: {missing}"
    );
}

#[test]
fn unknown_members_and_foreign_messages_are_rejected() {
    let arc = daemon_arc();
    let unknown = reply_string(&call(&arc, "Nope"));
    assert!(unknown.contains("unknown method"));

    let mut foreign =
        Message::new_method_call(CALL, OBJECT_PATH, "org.example.Other", "Foo").unwrap();
    foreign.set_serial(1);
    assert!(dispatch_call(&arc, &foreign).is_none());

    let signal = Message::new_signal(OBJECT_PATH, INTERFACE, "StateChanged").unwrap();
    assert!(dispatch_call(&arc, &signal).is_none());
}

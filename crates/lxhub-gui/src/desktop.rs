//! Optional freedesktop desktop notifications over the session D-Bus.

use std::collections::HashMap;

use zbus::zvariant::Value;

const NOTIFICATIONS_BUS: &str = "org.freedesktop.Notifications";
const NOTIFICATIONS_PATH: &str = "/org/freedesktop/Notifications";
const NOTIFICATIONS_INTERFACE: &str = "org.freedesktop.Notifications";

/// Sends one notification on a short-lived thread so a missing or slow desktop
/// notification daemon can never block the caller.
pub fn spawn_notification(summary: String, body: String) {
    let _ = std::thread::Builder::new()
        .name("lxhub-osd".into())
        .spawn(move || {
            let _ = send_notification(&summary, &body);
        });
}

fn send_notification(summary: &str, body: &str) -> Result<(), zbus::Error> {
    let connection = zbus::blocking::Connection::session()?;
    let proxy = zbus::blocking::Proxy::new(
        &connection,
        NOTIFICATIONS_BUS,
        NOTIFICATIONS_PATH,
        NOTIFICATIONS_INTERFACE,
    )?;
    let hints = HashMap::<String, Value<'static>>::new();
    let _: u32 = proxy.call(
        "Notify",
        &(
            lxhub_core::APP_NAME.to_string(),
            0u32,
            String::new(),
            summary.to_string(),
            body.to_string(),
            Vec::<String>::new(),
            hints,
            3000i32,
        ),
    )?;
    Ok(())
}

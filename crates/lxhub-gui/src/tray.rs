//! System tray icon and menu for LX-Hub-Next.
//!
//! Closing the main window only hides it; the tray menu is the explicit way to
//! restore the window or quit the application. Left-click restore is wired where
//! the platform reports tray click events (not on Linux without `linux-ksni`).

use tauri::{
    AppHandle, Manager, Runtime,
    menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem},
    tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
};

const TRAY_ID: &str = "lx-hub";
const TRAY_TITLE: &str = "LX Hub";
const SHOW_ID: &str = "show";
const STOP_MACROS_ID: &str = "stop-macros";
const QUIT_ID: &str = "quit";

/// Creates the tray icon and wires its menu / click handlers.
///
/// Tauri keeps the tray icon alive for the process lifetime, so the returned
/// handle does not need to be stored by the caller.
pub fn setup<R: Runtime>(app: &tauri::App<R>) -> tauri::Result<()> {
    let show = MenuItem::with_id(
        app,
        SHOW_ID,
        format!("Show {}", lxhub_core::APP_NAME),
        true,
        None::<&str>,
    )?;
    let stop_macros = MenuItem::with_id(
        app,
        STOP_MACROS_ID,
        "Stop all macros (Ctrl+Alt+Shift+F12)",
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(
        app,
        QUIT_ID,
        format!("Quit {}", lxhub_core::APP_NAME),
        true,
        None::<&str>,
    )?;
    let separator = PredefinedMenuItem::separator(app)?;
    let menu = Menu::with_items(app, &[&show, &stop_macros, &separator, &quit])?;

    let mut builder = TrayIconBuilder::<R>::with_id(TRAY_ID)
        .menu(&menu)
        // On Linux (linux-ksni) `title` becomes the StatusNotifierItem Title;
        // KDE Plasma renders it next to the tray icon and uses it as the
        // tooltip title. The tooltip text is the SNI ToolTip description.
        .title(TRAY_TITLE)
        .tooltip(lxhub_core::APP_NAME)
        .show_menu_on_left_click(false)
        .on_menu_event(
            |app: &AppHandle<R>, event: MenuEvent| match event.id().as_ref() {
                SHOW_ID => show_main_window(app),
                STOP_MACROS_ID => {
                    if let Some(channel) = app.try_state::<crate::ipc::MacroChannel>() {
                        let _ = channel.stop_all();
                    }
                }
                QUIT_ID => app.exit(0),
                _ => {}
            },
        )
        .on_tray_icon_event(|tray: &TrayIcon<R>, event: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main_window(tray.app_handle());
            }
        });

    if let Ok(icon) = tauri::image::Image::from_bytes(include_bytes!("../icons/32x32.png")) {
        builder = builder.icon(icon);
    }

    builder.build(app)?;
    Ok(())
}

/// Restores and focuses the main window when it is hidden or minimized.
pub(crate) fn show_main_window<R: Runtime>(app: &AppHandle<R>) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn tooltip(snapshot: Option<&crate::messages::DeviceSnapshot>) -> String {
    if let Some(device) = snapshot
        && matches!(device.connection.as_str(), "wireless" | "receiver")
        && let Some(battery) = device.battery
        && let Some(percent) = battery.percent
    {
        let prefix = if battery.is_charging() { "⚡ " } else { "" };
        return format!(
            "{} — {}: {prefix}{percent}%",
            lxhub_core::APP_NAME,
            device.device_name
        );
    }
    lxhub_core::APP_NAME.into()
}

/// Queues a tray tooltip update on the main thread.
///
/// `TrayIcon::set_tooltip` dispatches through `run_on_main_thread_blocking`, so
/// calling it directly from the HID++ worker thread blocks that thread until
/// the main thread runs the task. During shutdown/restart the main thread joins
/// the worker, which deadlocked the old process (window visible, hidraw still
/// held). Scheduling the setter non-blocking from the main thread avoids that.
pub fn update_tooltip<R: Runtime>(
    app: &AppHandle<R>,
    snapshot: Option<&crate::messages::DeviceSnapshot>,
) {
    let text = tooltip(snapshot);
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        if let Some(tray) = handle.tray_by_id(TRAY_ID) {
            let _ = tray.set_tooltip(Some(text));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use lxhub_core::{BatteryReading, BatteryStatus};

    #[test]
    fn tooltip_tracks_active_wireless_battery() {
        let mut device = crate::messages::DeviceSnapshot::default();
        let app = lxhub_core::APP_NAME;
        assert!(device.battery.is_none());
        assert_eq!(tooltip(None), app);
        assert_eq!(tooltip(Some(&device)), app);
        device.connection = "receiver".into();
        device.device_name = "G502 X".into();
        device.battery = Some(BatteryReading {
            percent: Some(74),
            status: BatteryStatus::Discharging,
        });
        assert_eq!(tooltip(Some(&device)), format!("{app} — G502 X: 74%"));
        device.battery.as_mut().unwrap().status = BatteryStatus::Charging;
        assert_eq!(tooltip(Some(&device)), format!("{app} — G502 X: ⚡ 74%"));
        device.battery.as_mut().unwrap().percent = None;
        assert_eq!(tooltip(Some(&device)), app);
    }
}

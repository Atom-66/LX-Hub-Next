slint::include_modules!();

mod actions;
mod backup;
mod bridge;
mod messages;
mod report;
mod session;
mod session_ops;
mod worker;

use std::sync::mpsc;

use slint::{ComponentHandle, ModelRc, VecModel};

use crate::messages::{Command, Event};

fn main() -> Result<(), slint::PlatformError> {
    let ui = AppWindow::new()?;

    let (tx_cmd, rx_cmd) = mpsc::channel::<Command>();

    // Worker -> UI: every event is posted to the UI thread through Slint's
    // event loop, so the worker never blocks and the UI never polls.
    let weak = ui.as_weak();
    let emitter: worker::Emitter = Box::new(move |event: Event| {
        let weak = weak.clone();
        let _ = slint::invoke_from_event_loop(move || {
            if let Some(ui) = weak.upgrade() {
                bridge::apply_event(&ui, event);
            }
        });
    });
    let _worker = worker::spawn_worker(rx_cmd, emitter);

    {
        let state = ui.global::<UiState>();

        state.set_app_version(env!("CARGO_PKG_VERSION").into());
        state.set_maintainer(lxhub_core::MAINTAINER.into());
        state.set_site_url(lxhub_core::SITE_URL.into());
        state.set_repo_url(lxhub_core::REPO_URL.into());
        state.set_app_id(lxhub_core::APP_ID.into());
        state.set_gshift_note(
            "G-Shift alternate bindings are not exposed by the domain model yet; the primary layer is fully editable."
                .into(),
        );

        let initial_actions: Vec<ActionOption> = actions::assignable_actions()
            .iter()
            .map(|option| ActionOption {
                token: option.token.into(),
                label: option.label.into(),
            })
            .collect();
        state.set_actions(ModelRc::new(VecModel::from(initial_actions)));

        let tx = tx_cmd.clone();
        state.on_refresh_devices(move || {
            let _ = tx.send(Command::RefreshDevices);
        });
        let tx = tx_cmd.clone();
        state.on_select_device(move |path| {
            let _ = tx.send(Command::SelectDevice(path.as_str().to_string()));
        });
        let tx = tx_cmd.clone();
        state.on_set_dpi(move |dpi| {
            if let Ok(dpi) = u16::try_from(dpi) {
                let _ = tx.send(Command::SetDpi(dpi));
            }
        });
        let tx = tx_cmd.clone();
        state.on_set_active_stage(move |index| {
            if let Ok(index) = u8::try_from(index) {
                let _ = tx.send(Command::SetActiveStage(index));
            }
        });
        let tx = tx_cmd.clone();
        state.on_edit_stage_dpi(move |stage, dpi| {
            if let (Ok(stage), Ok(dpi)) = (u8::try_from(stage), u16::try_from(dpi)) {
                let _ = tx.send(Command::EditStageDpi { stage, dpi });
            }
        });
        let tx = tx_cmd.clone();
        state.on_set_rate(move |hz| {
            if let Ok(hz) = u16::try_from(hz) {
                if let Some(rate) = lxhub_core::PollingRate::from_hz(hz) {
                    let _ = tx.send(Command::SetRate(rate));
                }
            }
        });
        let tx = tx_cmd.clone();
        state.on_assign_action(move |button, token| {
            if let Ok(button) = u8::try_from(button) {
                let _ = tx.send(Command::AssignAction {
                    button,
                    token: token.as_str().to_string(),
                });
            }
        });
        let tx = tx_cmd.clone();
        state.on_activate_profile(move |slot| {
            if let Ok(slot) = u8::try_from(slot) {
                let _ = tx.send(Command::ActivateProfile(slot));
            }
        });
        let tx = tx_cmd.clone();
        state.on_refresh_profiles(move || {
            let _ = tx.send(Command::RefreshProfiles);
        });
        let tx = tx_cmd.clone();
        state.on_backup_profiles(move |path| {
            let _ = tx.send(Command::Backup(path.as_str().to_string()));
        });
        let tx = tx_cmd.clone();
        state.on_restore_profiles(move |path| {
            let _ = tx.send(Command::Restore(path.as_str().to_string()));
        });
        let tx = tx_cmd.clone();
        state.on_apply_lighting(move |zone, kind, r, g, b, period| {
            let _ = tx.send(Command::ApplyLighting {
                zone: zone.clamp(0, i32::from(u8::MAX)) as u8,
                kind: kind.clamp(0, 4) as u8,
                rgb: (
                    r.clamp(0, 255) as u8,
                    g.clamp(0, 255) as u8,
                    b.clamp(0, 255) as u8,
                ),
                period_ms: period.clamp(0, i32::from(u16::MAX)) as u16,
            });
        });
        let tx = tx_cmd.clone();
        state.on_refresh_diagnostics(move || {
            let _ = tx.send(Command::BuildDiagnostics);
        });
    }

    // Kick off initial discovery once the UI loop is ready to receive events.
    let _ = tx_cmd.send(Command::RefreshDevices);

    let result = ui.run();
    let _ = tx_cmd.send(Command::Shutdown);
    result
}

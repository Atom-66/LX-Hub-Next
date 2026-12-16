//! Translates worker [`Event`]s into Slint property/model updates on the UI thread.

use slint::{ComponentHandle, ModelRc, VecModel};

use lxhub_core::Profile;

use crate::actions::{action_label, assignable_actions, button_spots};
use crate::messages::Event;
use crate::{
    ActionOption, AppWindow, ButtonRow, ButtonSpot, DeviceRow, DpiStageRow, ProfileRow, RateRow,
    UiState, ZoneRow,
};

/// Applies one worker event to the window's shared [`UiState`] global.
pub fn apply_event(ui: &AppWindow, event: Event) {
    let state = ui.global::<UiState>();
    match event {
        Event::Busy(busy) => state.set_busy(busy),
        Event::Devices(entries) => {
            let rows: Vec<DeviceRow> = entries
                .into_iter()
                .map(|entry| DeviceRow {
                    label: entry.label.into(),
                    short: entry.short.into(),
                    path: entry.path.into(),
                    accessible: entry.accessible,
                    supported: entry.supported,
                })
                .collect();
            state.set_devices(ModelRc::new(VecModel::from(rows)));
        }
        Event::Profiles { profiles, active } => {
            let rows: Vec<ProfileRow> = profiles
                .iter()
                .map(|profile| ProfileRow {
                    index: i32::from(profile.index),
                    name: profile_name(profile).into(),
                    summary: profile_summary(profile).into(),
                    dpi: i32::from(profile.active_dpi_level().map(|level| level.x).unwrap_or(0)),
                    rate: format!("{} Hz", profile.polling_rate.as_hz()).into(),
                    active: profile.index == active,
                })
                .collect();
            state.set_profiles(ModelRc::new(VecModel::from(rows)));
        }
        Event::Diagnostics(text) => {
            state.set_diagnostics_lines(text.lines().count() as i32);
            state.set_diagnostics_text(text.into());
        }
        Event::Toast { message, error } => {
            state.set_toast_message(message.into());
            state.set_toast_error(error);
            state.set_toast_visible(true);
        }
        Event::Snapshot(snapshot) => {
            let caps = snapshot.capabilities.clone();
            state.set_connected(true);
            state.set_busy(false);
            state.set_device_name(snapshot.device_name.clone().into());
            state.set_device_path(snapshot.path.clone().into());
            let model = if snapshot.model_name.is_empty() {
                snapshot.model_id.clone()
            } else {
                snapshot.model_name.clone()
            };
            state.set_model_name(model.into());
            state.set_connection_label(snapshot.connection.clone().into());
            state.set_firmware(snapshot.firmware.clone().into());
            state.set_has_battery(caps.supports_battery());
            state.set_battery_text(snapshot.battery_text.clone().into());
            state.set_has_rgb(caps.supports_rgb());
            if !caps.supports_rgb() && state.get_active_tab() == 3 {
                state.set_active_tab(0);
            }
            state.set_has_gshift(caps.has_gshift);
            if !caps.has_gshift && state.get_layer() == 1 {
                state.set_layer(0);
            }
            state.set_button_count(i32::from(caps.button_count));
            state.set_dpi_min(i32::from(caps.dpi.min));
            state.set_dpi_max(i32::from(caps.dpi.max));
            state.set_dpi_step(i32::from(caps.dpi.step.max(1)));
            state.set_current_dpi(i32::from(snapshot.current_dpi));
            state.set_current_rate(i32::from(snapshot.current_rate.as_hz()));
            state.set_active_stage(i32::from(snapshot.active_stage));
            state.set_active_profile_slot(i32::from(snapshot.active_profile_slot));
            let profile_name = if snapshot.active_profile_name.trim().is_empty() {
                format!("Profile {}", snapshot.active_profile_slot + 1)
            } else {
                snapshot.active_profile_name.clone()
            };
            state.set_active_profile_name(profile_name.into());
            state.set_led_zones(i32::from(snapshot.led_zones));

            let stages: Vec<DpiStageRow> = snapshot
                .dpi_stages
                .iter()
                .enumerate()
                .map(|(index, level)| DpiStageRow {
                    index: index as i32,
                    dpi: i32::from(level.x),
                    active: index == usize::from(snapshot.active_stage),
                })
                .collect();
            state.set_dpi_stages(ModelRc::new(VecModel::from(stages)));

            let rates: Vec<RateRow> = caps
                .polling_rates
                .iter()
                .map(|rate| RateRow {
                    hz: i32::from(rate.as_hz()),
                    selected: *rate == snapshot.current_rate,
                })
                .collect();
            state.set_rates(ModelRc::new(VecModel::from(rates)));

            let buttons: Vec<ButtonRow> = (1..=caps.button_count)
                .map(|button| {
                    let label = snapshot
                        .buttons
                        .iter()
                        .find(|assignment| assignment.button == button)
                        .map(|assignment| action_label(&assignment.action))
                        .unwrap_or_else(|| "Unassigned".to_string());
                    ButtonRow {
                        button: i32::from(button),
                        label: format!("Button {button}").into(),
                        action: label.into(),
                    }
                })
                .collect();
            state.set_buttons(ModelRc::new(VecModel::from(buttons)));

            let spots: Vec<ButtonSpot> = button_spots(caps.button_count, caps.has_gshift)
                .into_iter()
                .map(|spot| ButtonSpot {
                    button: i32::from(spot.button),
                    x: spot.x,
                    y: spot.y,
                    w: spot.w,
                    h: spot.h,
                    label: spot.label.into(),
                })
                .collect();
            state.set_spots(ModelRc::new(VecModel::from(spots)));

            let selected = state.get_selected_button();
            if selected < 1 || selected > i32::from(caps.button_count) {
                state.set_selected_button(1);
            }

            let zones: Vec<ZoneRow> = (0..snapshot.led_zones)
                .map(|index| ZoneRow {
                    index: i32::from(index),
                    label: format!("Zone {}", index + 1).into(),
                })
                .collect();
            state.set_zones(ModelRc::new(VecModel::from(zones)));
            if state.get_led_zone() >= i32::from(snapshot.led_zones) {
                state.set_led_zone(0);
            }

            let options: Vec<ActionOption> = assignable_actions()
                .iter()
                .filter(|option| option.token != "gshift" || caps.has_gshift)
                .map(|option| ActionOption {
                    token: option.token.into(),
                    label: option.label.into(),
                })
                .collect();
            state.set_actions(ModelRc::new(VecModel::from(options)));
        }
    }
}

fn profile_name(profile: &Profile) -> String {
    if profile.name.trim().is_empty() {
        format!("Profile {}", profile.index + 1)
    } else {
        profile.name.clone()
    }
}

fn profile_summary(profile: &Profile) -> String {
    let active = profile.active_dpi_level().map(|level| level.x).unwrap_or(0);
    format!(
        "{active} DPI · {} stage(s) · {} binding(s)",
        profile.dpi_levels.len(),
        profile.buttons.len()
    )
}

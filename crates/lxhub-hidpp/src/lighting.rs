//! High-level RGB lighting engine shared by `ColorLedEffects` (0x8070) and
//! `RgbEffects` (0x8071).
//!
//! Before writing an effect this module enumerates the device's own effect
//! lists and only ever sends an effect index the device advertised. A zone
//! that does not exist, or a mode whose effect id is absent from that zone's
//! list, is rejected with a clear error before any frame is written.
//! `RgbEffects` writes are wrapped in the `ALL_CLUSTERS` software-control
//! claim, preserving the control/event flags the device had before and
//! restoring them on release.
//!
//! `ColorLedEffects` (0x8070) writes volatile `setZoneEffect` frames without a
//! software-control claim: the firmware lets host frames override its running
//! effect and the host re-applies saved lighting after every reconnect (see
//! the policy note in [`crate::features::color_led`]). The version-1
//! `getSwControl` / `setSwControl` functions are ownership arbitration, not a
//! prerequisite for writing effects.
//!
//! Each claim reads the unit ID (`0x0003`) for the device currently on the
//! route. The lease records it so a release after the device on a receiver
//! slot changed (or two units swapped on a direct route) never clears the new
//! device's control; a later write to the new device claims control for it
//! instead of reusing the old lease. `setSwControl` replies must echo the
//! request flags before a claim or release is treated as acknowledged.

use lxhub_core::LightingEffect;

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::color_led::{self, ColorLedEffects, Persistence};
use crate::features::rgb_effects::{
    self, PERSISTENCE_VOLATILE, PowerModeTarget, RgbEffects, SW_CONTROL_ALL_CLUSTERS,
};
use crate::led::{
    EFFECT_ID_FIXED_COLOR, effect_id_candidates, effect_params, ui_kind_for_effect_id,
};
use crate::transport::Transport;

/// Which RGB feature drives the device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LightingFeature {
    ColorLedEffects,
    RgbEffects,
}

/// One zone's advertised lighting capabilities.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LightingZoneInfo {
    pub zone: u8,
    /// UI effect kinds (0 off, 1 static, 2 breathing, 3 cycle, 4 wave) the
    /// zone actually advertises.
    pub supported_effects: Vec<u8>,
    /// Per UI kind: the `(effect_index, effect_id)` advertised by the device.
    effect_targets: [Option<(u8, u16)>; 5],
}

impl LightingZoneInfo {
    pub fn target_for(&self, kind: u8) -> Option<(u8, u16)> {
        self.effect_targets
            .get(usize::from(kind))
            .copied()
            .flatten()
    }
}

/// Discovered lighting layout of one device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LightingInfo {
    pub feature: LightingFeature,
    pub zones: Vec<LightingZoneInfo>,
}

impl LightingInfo {
    pub fn zone(&self, zone: u8) -> Option<&LightingZoneInfo> {
        self.zones.iter().find(|entry| entry.zone == zone)
    }
}

/// Software-control claim held on an `RgbEffects` (0x8071) device.
///
/// `unit_id` is the `0x0003` unit identifier the device reported when the
/// claim was taken (`None` when the device does not expose 0x0003). Every
/// release re-reads it so a different device paired into the same receiver
/// slot is never handed the old device's flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RgbControlLease {
    previous_control: u8,
    previous_events: u8,
    unit_id: Option<[u8; 4]>,
}

impl RgbControlLease {
    /// Whether this lease describes the same physical device as `other`.
    pub fn same_device(&self, other: &Self) -> bool {
        self.unit_id == other.unit_id
    }
}

/// UI effect kind (0..=4) for a domain effect.
pub fn effect_kind(effect: &LightingEffect) -> u8 {
    match effect {
        LightingEffect::Off => 0,
        LightingEffect::Static(_) | LightingEffect::Custom(_) => 1,
        LightingEffect::Breathing { .. } => 2,
        LightingEffect::Cycle { .. } => 3,
        LightingEffect::Wave { .. } => 4,
    }
}

fn record_target(targets: &mut [Option<(u8, u16)>; 5], effect_index: u8, effect_id: u16) {
    let Some(kind) = ui_kind_for_effect_id(effect_id) else {
        return;
    };
    let slot = &mut targets[usize::from(kind)];
    match slot {
        None => *slot = Some((effect_index, effect_id)),
        // Prefer the configurable waveform breathing effect (10) over the
        // legacy pulsing/breathing id (2).
        Some((_, current)) if *current != effect_id && effect_id == 10 => {
            *slot = Some((effect_index, effect_id));
        }
        _ => {}
    }
}

fn finish_zone(zone: u8, mut targets: [Option<(u8, u16)>; 5]) -> LightingZoneInfo {
    // Off can always be realised by writing black to FixedColor when the
    // device does not advertise a dedicated Disabled effect.
    if targets[0].is_none()
        && let Some(fixed) = targets[1]
    {
        targets[0] = Some((fixed.0, EFFECT_ID_FIXED_COLOR));
    }
    let supported_effects = (0u8..=4)
        .filter(|kind| targets[usize::from(*kind)].is_some())
        .collect();
    LightingZoneInfo {
        zone,
        supported_effects,
        effect_targets: targets,
    }
}

/// Enumerates the device's RGB zones and the effects each zone advertises.
///
/// Returns `Ok(None)` when the device exposes neither `0x8070` nor `0x8071`;
/// unreadable zones are kept with an empty effect list so writes to them are
/// rejected instead of guessed.
pub fn discover_lighting<T: Transport>(
    client: &mut HidppClient<T>,
) -> Result<Option<LightingInfo>, HidppError> {
    if client.features().contains(rgb_effects::FEATURE_ID) {
        return discover_rgb_effects(client).map(Some);
    }
    if client.features().contains(color_led::FEATURE_ID) {
        return discover_color_led(client).map(Some);
    }
    Ok(None)
}

fn discover_rgb_effects<T: Transport>(
    client: &mut HidppClient<T>,
) -> Result<LightingInfo, HidppError> {
    let info = RgbEffects::get_info(client)?;
    let mut zones = Vec::with_capacity(usize::from(info.cluster_count));
    for cluster in 0..info.cluster_count {
        let mut targets = [None; 5];
        if let Ok(cluster_info) = RgbEffects::get_cluster_info(client, cluster) {
            for effect_index in 0..cluster_info.effect_count {
                if let Ok(effect) = RgbEffects::get_effect_info(client, cluster, effect_index) {
                    record_target(&mut targets, effect.effect_index, effect.effect_id);
                }
            }
        }
        zones.push(finish_zone(cluster, targets));
    }
    Ok(LightingInfo {
        feature: LightingFeature::RgbEffects,
        zones,
    })
}

fn discover_color_led<T: Transport>(
    client: &mut HidppClient<T>,
) -> Result<LightingInfo, HidppError> {
    let info = ColorLedEffects::get_info(client)?;
    let mut zones = Vec::with_capacity(usize::from(info.zone_count));
    for zone in 0..info.zone_count {
        let mut targets = [None; 5];
        if let Ok(zone_info) = ColorLedEffects::get_zone_info(client, zone) {
            for effect_index in 0..zone_info.effect_count {
                if let Ok(effect) =
                    ColorLedEffects::get_zone_effect_info(client, zone, effect_index)
                {
                    record_target(&mut targets, effect.effect_index, effect.effect_id);
                }
            }
        }
        zones.push(finish_zone(zone, targets));
    }
    Ok(LightingInfo {
        feature: LightingFeature::ColorLedEffects,
        zones,
    })
}

/// Reads the unit ID of the device that currently answers on this route.
fn device_unit<T: Transport>(
    client: &mut HidppClient<T>,
) -> Result<Option<[u8; 4]>, HidppError> {
    crate::features::device_information::DeviceInfo::unit_id(client)
}

/// Claims `ALL_CLUSTERS` software control on an `RgbEffects` device, recording
/// the flags the device reported beforehand and the device's unit ID.
///
/// A held lease is reused only while the same physical device still answers
/// on the route. If the unit ID changed, the old claim belongs to a device
/// that is no longer there; it is dropped (never replayed to the new device)
/// and control is claimed fresh for the new device. Idempotent while the same
/// device holds the lease.
///
/// The claim reply must echo the requested flags. If it does not, the
/// previous flags are restored (best effort) and the error is returned, so a
/// lost or mismatched acknowledgement never leaves control silently claimed.
pub fn ensure_rgb_control<T: Transport>(
    client: &mut HidppClient<T>,
    lease: &mut Option<RgbControlLease>,
) -> Result<(), HidppError> {
    let unit = device_unit(client)?;
    if let Some(held) = lease.as_ref() {
        if held.unit_id == unit {
            return Ok(());
        }
        // Another device answers on this route: the old lease is not ours to
        // release on it, and it cannot be reused for the new device.
        *lease = None;
    }
    let previous = RgbEffects::get_sw_control(client)?;
    let desired = previous.control | SW_CONTROL_ALL_CLUSTERS;
    if let Err(err) = RgbEffects::set_sw_control(client, desired, previous.events) {
        let _ = RgbEffects::set_sw_control(client, previous.control, previous.events);
        return Err(err);
    }
    *lease = Some(RgbControlLease {
        previous_control: previous.control,
        previous_events: previous.events,
        unit_id: unit,
    });
    Ok(())
}

/// Returns cluster control to the firmware, clearing only the
/// `ALL_CLUSTERS` bit from the flags the device had before the claim.
///
/// The release is sent only while the device still reports the unit ID the
/// lease recorded. A different device on the route (for example one paired
/// into the same receiver slot since) is left untouched and an error is
/// returned; a device without `0x0003` only matches a lease without one.
pub fn release_rgb_control<T: Transport>(
    client: &mut HidppClient<T>,
    lease: &mut Option<RgbControlLease>,
) -> Result<(), HidppError> {
    let Some(held) = lease.take() else {
        return Ok(());
    };
    let current = device_unit(client)?;
    if current != held.unit_id {
        return Err(HidppError::InvalidData(
            "another device is on this route; leaving its RGB control untouched".into(),
        ));
    }
    RgbEffects::set_sw_control(
        client,
        held.previous_control & !SW_CONTROL_ALL_CLUSTERS,
        held.previous_events,
    )
}

/// Applies `effect` to `zone` using the effect index that zone advertises.
///
/// Returns the HID++ effect id that was written. Zones and effects the device
/// does not advertise fail before any frame is sent.
pub fn apply_zone_effect<T: Transport>(
    client: &mut HidppClient<T>,
    info: &LightingInfo,
    lease: &mut Option<RgbControlLease>,
    zone: u8,
    effect: &LightingEffect,
) -> Result<u16, HidppError> {
    let Some(zone_info) = info.zone(zone) else {
        return Err(HidppError::InvalidData(format!(
            "lighting zone {} is not present on this device",
            zone + 1
        )));
    };
    let kind = effect_kind(effect);
    let Some((effect_index, effect_id)) = zone_info.target_for(kind) else {
        return Err(HidppError::InvalidData(format!(
            "lighting mode {} is not supported by zone {} on this device",
            kind,
            zone + 1
        )));
    };
    let params = effect_params(effect);

    match info.feature {
        LightingFeature::ColorLedEffects => {
            ColorLedEffects::set_zone_effect(
                client,
                zone,
                effect_index,
                params,
                Persistence::Volatile,
            )?;
        }
        LightingFeature::RgbEffects => {
            let before = *lease;
            ensure_rgb_control(client, lease)?;
            let result = RgbEffects::set_cluster_effect(
                client,
                zone,
                effect_index,
                params,
                PERSISTENCE_VOLATILE,
                PowerModeTarget::FullPower,
            );
            if result.is_err() && *lease != before {
                // Roll back a claim this call took (or took over after a
                // device swap) before the effect failed.
                let _ = release_rgb_control(client, lease);
            }
            result?;
        }
    }
    Ok(effect_id)
}

/// Convenience wrapper: returns the preferred effect id for a UI kind without
/// touching the device (used by diagnostics/tests).
pub fn preferred_effect_ids(effect: &LightingEffect) -> &'static [u16] {
    effect_id_candidates(effect)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framing::{DEVICE_INDEX_DIRECT, Report};
    use crate::transport::MockTransport;
    use lxhub_core::RgbColor;

    const RGB_FEATURE_INDEX: u8 = 8;

    fn rgb_device(effects: &'static [u16; 3], fail_set: bool) -> HidppClient<MockTransport> {
        let mut client = HidppClient::new(
            MockTransport::new(move |req: &Report| match req.function_id() {
                // getInfo / getClusterInfo / getEffectInfo
                0 => {
                    let params = req.params();
                    if params[0] == 0xFF && params[1] == 0xFF {
                        return req.reply_long(&[0xFF, 0xFF, 1, 0, 1, 0, 0, 0]);
                    }
                    if params[1] == 0xFF {
                        return req.reply_long(&[params[0], 0xFF, 0, 1, 3, 1, 1, 0]);
                    }
                    let id = effects[usize::from(params[1].min(2))];
                    let mut row = [0u8; 8];
                    row[0] = params[0];
                    row[1] = params[1];
                    row[2..4].copy_from_slice(&id.to_be_bytes());
                    row[6..8].copy_from_slice(&1000u16.to_be_bytes());
                    req.reply_long(&row)
                }
                5 => {
                    if req.params()[0] == 0 {
                        req.reply(&[0, 0x80, 0x01])
                    } else {
                        let params = req.params();
                        req.reply(&[params[0], params[1], params[2]])
                    }
                }
                1 => {
                    if fail_set {
                        Ok(req.error_reply(2))
                    } else {
                        req.reply(&[])
                    }
                }
                _ => Err(HidppError::InvalidData("unexpected function".into())),
            }),
            DEVICE_INDEX_DIRECT,
        );
        client
            .features_mut()
            .insert(rgb_effects::FEATURE_ID, RGB_FEATURE_INDEX);
        client
    }

    #[test]
    fn discovery_maps_advertised_effect_ids_to_ui_kinds() {
        let mut client = rgb_device(&[1, 10, 4], false);
        let info = discover_lighting(&mut client).unwrap().unwrap();
        assert_eq!(info.feature, LightingFeature::RgbEffects);
        let zone = info.zone(0).unwrap();
        assert_eq!(zone.supported_effects, vec![0, 1, 2, 4]);
        assert_eq!(zone.target_for(1), Some((0, 1)));
        assert_eq!(zone.target_for(2), Some((1, 10)));
        assert_eq!(zone.target_for(4), Some((2, 4)));
        assert_eq!(zone.target_for(3), None, "cycle is not advertised");
        assert_eq!(
            zone.target_for(0),
            Some((0, 1)),
            "off falls back to black static"
        );
    }

    #[test]
    fn apply_static_claims_control_preserving_flags_and_sends_valid_effect() {
        let mut client = rgb_device(&[1, 10, 4], false);
        let info = discover_lighting(&mut client).unwrap().unwrap();
        let mut lease = None;
        let effect = LightingEffect::Static(RgbColor::new(34, 211, 238));
        assert_eq!(
            apply_zone_effect(&mut client, &info, &mut lease, 0, &effect).unwrap(),
            1
        );
        assert!(lease.is_some());
        let written = client.transport().written();
        let sw_set = written
            .iter()
            .rev()
            .find(|report| report.feature_index == RGB_FEATURE_INDEX && report.function_id() == 5)
            .unwrap();
        assert_eq!(&sw_set.params()[..3], &[1, 0x81, 0x01]);
        let set = written
            .iter()
            .rev()
            .find(|report| report.feature_index == RGB_FEATURE_INDEX && report.function_id() == 1)
            .unwrap();
        assert_eq!(set.params()[0], 0);
        assert_eq!(set.params()[1], 0);
        assert_eq!(&set.params()[2..5], &[34, 211, 238]);
        assert_eq!(set.params()[12], PERSISTENCE_VOLATILE);

        // A second apply reuses the held lease and does not re-claim control.
        let before = client.transport().written().len();
        apply_zone_effect(
            &mut client,
            &info,
            &mut lease,
            0,
            &LightingEffect::Wave { period_ms: 1500 },
        )
        .unwrap();
        let new_reports = &client.transport().written()[before..];
        assert!(new_reports.iter().all(|report| report.function_id() == 1));
        let wave = new_reports.last().unwrap();
        assert_eq!(wave.params()[1], 2, "wave uses its advertised slot");
        assert_eq!(&wave.params()[8..10], &[0x05, 0xDC]);

        // Releasing restores the pre-claim control byte without ALL_CLUSTERS.
        release_rgb_control(&mut client, &mut lease).unwrap();
        assert!(lease.is_none());
        let restored = client.transport().last_written().unwrap();
        assert_eq!(&restored.params()[..3], &[1, 0x80, 0x01]);
    }

    #[test]
    fn unsupported_effect_or_zone_sends_no_effect_or_control_frames() {
        let mut client = rgb_device(&[1, 10, 4], false);
        let info = discover_lighting(&mut client).unwrap().unwrap();
        let before = client.transport().written().len();
        let mut lease = None;
        let err = apply_zone_effect(
            &mut client,
            &info,
            &mut lease,
            0,
            &LightingEffect::Cycle { period_ms: 1000 },
        )
        .unwrap_err();
        assert!(err.to_string().contains("not supported"), "{err}");
        assert!(client.transport().written()[before..].is_empty());

        let err = apply_zone_effect(
            &mut client,
            &info,
            &mut lease,
            1,
            &LightingEffect::Static(RgbColor::WHITE),
        )
        .unwrap_err();
        assert!(err.to_string().contains("not present"), "{err}");
        assert!(client.transport().written()[before..].is_empty());
    }

    #[test]
    fn failed_effect_rolls_back_a_fresh_control_claim() {
        let mut client = rgb_device(&[1, 10, 4], true);
        let info = discover_lighting(&mut client).unwrap().unwrap();
        let before = client.transport().written().len();
        let mut lease = None;
        assert!(
            apply_zone_effect(
                &mut client,
                &info,
                &mut lease,
                0,
                &LightingEffect::Static(RgbColor::WHITE),
            )
            .is_err()
        );
        assert!(lease.is_none());
        let reports = &client.transport().written()[before..];
        let claims: Vec<_> = reports
            .iter()
            .filter(|report| report.function_id() == 5 && report.params()[0] == 1)
            .collect();
        assert_eq!(claims.len(), 2, "claim and rollback");
        assert_eq!(&claims[1].params()[..3], &[1, 0x80, 0x01]);
    }

    const UNIT_FEATURE_INDEX: u8 = 9;

    fn rgb_unit_device(
        unit: std::sync::Arc<std::sync::Mutex<[u8; 4]>>,
        corrupt_claim_echo: bool,
        fail_set: bool,
        sw_control: std::sync::Arc<std::sync::Mutex<u8>>,
        sw_writes: std::sync::Arc<std::sync::Mutex<Vec<[u8; 3]>>>,
    ) -> HidppClient<MockTransport> {
        let mut client = HidppClient::new(
            MockTransport::new(move |req: &Report| {
                if req.feature_index == UNIT_FEATURE_INDEX {
                    let u = *unit.lock().unwrap();
                    return req.reply_long(&[0, u[0], u[1], u[2], u[3]]);
                }
                match req.function_id() {
                    0 => {
                        let params = req.params();
                        if params[0] == 0xFF && params[1] == 0xFF {
                            return req.reply_long(&[0xFF, 0xFF, 1, 0, 1, 0, 0, 0]);
                        }
                        if params[1] == 0xFF {
                            return req.reply_long(&[params[0], 0xFF, 0, 1, 2, 1, 1, 0]);
                        }
                        let id = if params[1] == 0 { 1u16 } else { 10u16 };
                        let mut row = [0u8; 8];
                        row[0] = params[0];
                        row[1] = params[1];
                        row[2..4].copy_from_slice(&id.to_be_bytes());
                        row[6..8].copy_from_slice(&1000u16.to_be_bytes());
                        req.reply_long(&row)
                    }
                    5 => {
                        let params = req.params();
                        if params[0] == 0 {
                            let control = *sw_control.lock().unwrap();
                            req.reply(&[0, control, 0x01])
                        } else {
                            let mut control = sw_control.lock().unwrap();
                            *control = params[1];
                            sw_writes
                                .lock()
                                .unwrap()
                                .push([params[0], params[1], params[2]]);
                            if corrupt_claim_echo && params[1] & 1 == 1 {
                                return req.reply(&[1, 0x00, params[2]]);
                            }
                            req.reply(&[params[0], params[1], params[2]])
                        }
                    }
                    1 => {
                        if fail_set {
                            Ok(req.error_reply(2))
                        } else {
                            req.reply(&[])
                        }
                    }
                    _ => Err(HidppError::InvalidData("unexpected function".into())),
                }
            }),
            DEVICE_INDEX_DIRECT,
        );
        client
            .features_mut()
            .insert(rgb_effects::FEATURE_ID, RGB_FEATURE_INDEX);
        client
            .features_mut()
            .insert_version(crate::features::device_information::FEATURE_ID, UNIT_FEATURE_INDEX, 1);
        client
    }

    #[test]
    fn lease_records_unit_id_and_release_skips_a_replaced_device() {
        use std::sync::{Arc, Mutex};
        let unit = Arc::new(Mutex::new([0x11, 0x22, 0x33, 0x44]));
        let sw_control = Arc::new(Mutex::new(0x82u8));
        let sw_writes = Arc::new(Mutex::new(Vec::new()));
        let mut client = rgb_unit_device(
            Arc::clone(&unit),
            false,
            false,
            Arc::clone(&sw_control),
            Arc::clone(&sw_writes),
        );
        let info = discover_lighting(&mut client).unwrap().unwrap();
        let mut lease = None;
        apply_zone_effect(
            &mut client,
            &info,
            &mut lease,
            0,
            &LightingEffect::Static(RgbColor::new(1, 2, 3)),
        )
        .unwrap();
        assert!(lease.is_some());
        assert_eq!(sw_writes.lock().unwrap().len(), 1);
        assert_eq!(*sw_control.lock().unwrap(), 0x83);

        // The device on the route is replaced (same slot, different unit).
        *unit.lock().unwrap() = [0xAA, 0xBB, 0xCC, 0xDD];
        *sw_control.lock().unwrap() = 0x92;
        let err = release_rgb_control(&mut client, &mut lease).unwrap_err();
        assert!(err.to_string().contains("another device"), "{err}");
        assert!(lease.is_none(), "stale lease is dropped");
        assert_eq!(
            sw_writes.lock().unwrap().len(),
            1,
            "no setSwControl is sent to the replacement device"
        );
        assert_eq!(*sw_control.lock().unwrap(), 0x92);

        // A write to the replacement claims control fresh for its own unit,
        // then releases it to that same device.
        apply_zone_effect(
            &mut client,
            &info,
            &mut lease,
            0,
            &LightingEffect::Static(RgbColor::new(4, 5, 6)),
        )
        .unwrap();
        {
            let writes = sw_writes.lock().unwrap();
            assert_eq!(writes.len(), 2);
            assert_eq!(writes[1], [1, 0x93, 0x01]);
        }
        assert_eq!(*sw_control.lock().unwrap(), 0x93);
        release_rgb_control(&mut client, &mut lease).unwrap();
        assert_eq!(*sw_control.lock().unwrap(), 0x92);
    }

    #[test]
    fn mismatched_claim_echo_restores_flags_and_leaves_no_lease() {
        use std::sync::{Arc, Mutex};
        let unit = Arc::new(Mutex::new([1, 2, 3, 4]));
        let sw_control = Arc::new(Mutex::new(0x82u8));
        let sw_writes = Arc::new(Mutex::new(Vec::new()));
        let mut client = rgb_unit_device(
            unit,
            true,
            false,
            Arc::clone(&sw_control),
            Arc::clone(&sw_writes),
        );
        let info = discover_lighting(&mut client).unwrap().unwrap();
        let mut lease = None;
        let err = apply_zone_effect(
            &mut client,
            &info,
            &mut lease,
            0,
            &LightingEffect::Static(RgbColor::new(1, 2, 3)),
        )
        .unwrap_err();
        assert!(err.to_string().contains("did not echo"), "{err}");
        assert!(lease.is_none());
        // Claim (0x83) followed by best-effort restore (0x82).
        assert_eq!(
            *sw_writes.lock().unwrap(),
            vec![[1, 0x83, 0x01], [1, 0x82, 0x01]]
        );
        assert_eq!(*sw_control.lock().unwrap(), 0x82);
    }

    #[test]
    fn color_led_controller_selects_advertised_effect_index() {
        let mut client = HidppClient::new(
            MockTransport::new(|req: &Report| match req.function_id() {
                0 => req.reply_long(&[1, 0, 1, 0, 0x15]),
                1 => req.reply_long(&[req.params()[0], 0, 2, 2, 1]),
                2 => {
                    let effect_index = req.params()[1];
                    let id = if effect_index == 0 { 0u16 } else { 1u16 };
                    let mut row = [0u8; 8];
                    row[0] = req.params()[0];
                    row[1] = effect_index;
                    row[2..4].copy_from_slice(&id.to_be_bytes());
                    row[6..8].copy_from_slice(&500u16.to_be_bytes());
                    req.reply_long(&row)
                }
                3 => req.reply(&[]),
                _ => Err(HidppError::InvalidData("unexpected function".into())),
            }),
            DEVICE_INDEX_DIRECT,
        );
        client
            .features_mut()
            .insert(color_led::FEATURE_ID, RGB_FEATURE_INDEX);
        let info = discover_lighting(&mut client).unwrap().unwrap();
        assert_eq!(info.feature, LightingFeature::ColorLedEffects);
        let zone = info.zone(0).unwrap();
        assert_eq!(zone.supported_effects, vec![0, 1]);
        let mut lease = None;
        let effect = LightingEffect::Static(RgbColor::new(1, 2, 3));
        apply_zone_effect(&mut client, &info, &mut lease, 0, &effect).unwrap();
        let set = client.transport().last_written().unwrap();
        assert_eq!(set.function_id(), 3);
        assert_eq!(set.params()[0], 0);
        assert_eq!(set.params()[1], 1, "FixedColor is effect index 1");
        assert_eq!(&set.params()[2..5], &[1, 2, 3]);
        assert_eq!(set.params()[12], 0, "volatile");
        assert!(lease.is_none(), "0x8070 needs no sw-control claim");

        // Off uses the Disabled effect index 0.
        apply_zone_effect(&mut client, &info, &mut lease, 0, &LightingEffect::Off).unwrap();
        let off = client.transport().last_written().unwrap();
        assert_eq!(off.params()[1], 0);
        assert_eq!(&off.params()[2..5], &[0, 0, 0]);
    }
}
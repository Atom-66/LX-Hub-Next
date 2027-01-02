//! HID++ 2.0 feature 0x1b04 – ReprogControlsV4 / SpecialKeysMseButtons.
//!
//! Enumerates reprogrammable physical and virtual controls (mouse buttons,
//! keyboard keys, hotkeys), exposes their capability flags (reprogrammable,
//! divertable, persistently divertable, raw XY, raw wheel, analytics) and lets
//! host software divert a control, read its reporting state, or remap it to
//! another control ID. Diverted controls report presses through
//! `divertedButtonsEvent` notifications (function 0) carrying up to four
//! currently pressed control IDs.
//!
//! Protocol functions:
//! - 0 `getCount()` -> byte 0 = number of rows in the control table
//! - 1 `getCidInfo(index)` -> 16-byte row: cid (BE u16), task id (BE u16),
//!   primary flags, position, group, group mask, additional flags
//! - 2 `getCidReporting(cid)` -> reporting state for one control
//! - 3 `setCidReporting(cid, change)` -> applied change echo
//! - 4 `getCapabilities()` -> byte 0 bit 0 = `resetAllCidReportSettings`
//! - 5 `resetAllCidReportSettings()`
//!
//! The wire layout and control-ID table follow the public HID++
//! ReprogControlsV4 special-keys documentation. Logitech G-series mice such
//! as the G502 X family do not
//! advertise this feature at all; they keep their button map in onboard
//! profile flash (feature 0x8100), while 0x1b04 remapping can only select
//! another control ID the device already knows, not a free-form keystroke.

use crate::client::HidppClient;
use crate::error::HidppError;
use crate::features::{be_u16, require_params};
use crate::framing::Report;
use crate::transport::Transport;

pub const FEATURE_ID: u16 = 0x1b04;

const FN_GET_COUNT: u8 = 0x00;
const FN_GET_CID_INFO: u8 = 0x01;
const FN_GET_CID_REPORTING: u8 = 0x02;
const FN_SET_CID_REPORTING: u8 = 0x03;
const FN_GET_CAPABILITIES: u8 = 0x04;
const FN_RESET_ALL_REPORT_SETTINGS: u8 = 0x05;

pub const SET_CID_REPORTING_FUNCTION: u8 = FN_SET_CID_REPORTING;

/// A HID++ control ID.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ControlNumber(pub u16);

impl ControlNumber {
    pub const fn new(raw: u16) -> Self {
        Self(raw)
    }
}

/// A HID++ task ID associated with a control.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TaskNumber(pub u16);

/// Capability flags from a `getCidInfo` row (low byte at bit 0..7, high byte
/// at bit 8..15).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct ControlCapabilities(pub u16);

impl ControlCapabilities {
    pub const MOUSE: u16 = 1 << 0;
    pub const FUNCTION_KEY: u16 = 1 << 1;
    pub const HOTKEY: u16 = 1 << 2;
    pub const FN_TOGGLE: u16 = 1 << 3;
    pub const REPROGRAMMABLE: u16 = 1 << 4;
    pub const DIVERTABLE: u16 = 1 << 5;
    pub const PERSISTENTLY_DIVERTABLE: u16 = 1 << 6;
    pub const VIRTUAL_CONTROL: u16 = 1 << 7;
    pub const RAW_XY: u16 = 1 << 8;
    pub const FORCE_RAW_XY: u16 = 1 << 9;
    pub const ANALYTICS_KEY_EVENTS: u16 = 1 << 10;
    pub const RAW_WHEEL: u16 = 1 << 11;

    pub const fn raw(self) -> u16 {
        self.0
    }

    pub const fn contains(self, bits: u16) -> bool {
        self.0 & bits == bits
    }

    pub const fn is_mouse(self) -> bool {
        self.contains(Self::MOUSE)
    }

    pub const fn is_divertable(self) -> bool {
        self.contains(Self::DIVERTABLE)
    }

    pub const fn is_persistently_divertable(self) -> bool {
        self.contains(Self::PERSISTENTLY_DIVERTABLE)
    }

    pub const fn is_virtual_control(self) -> bool {
        self.contains(Self::VIRTUAL_CONTROL)
    }

    pub const fn supports_raw_xy(self) -> bool {
        self.contains(Self::RAW_XY)
    }

    pub const fn supports_force_raw_xy(self) -> bool {
        self.contains(Self::FORCE_RAW_XY)
    }

    pub const fn supports_analytics_key_events(self) -> bool {
        self.contains(Self::ANALYTICS_KEY_EVENTS)
    }

    pub const fn supports_raw_wheel(self) -> bool {
        self.contains(Self::RAW_WHEEL)
    }
}

/// One row of the device control table (`getCidInfo`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlRow {
    pub cid: ControlNumber,
    pub task_id: TaskNumber,
    pub flags: ControlCapabilities,
    pub position: u8,
    pub group: u8,
    pub group_mask: u8,
}

impl ControlRow {
    fn from_payload(payload: &[u8]) -> Result<Self, HidppError> {
        require_params(payload, 9, "ReprogControls.getCidInfo")?;
        Ok(Self {
            cid: ControlNumber(be_u16(payload, 0)?),
            task_id: TaskNumber(be_u16(payload, 2)?),
            flags: ControlCapabilities(u16::from(payload[4]) | (u16::from(payload[8]) << 8)),
            position: payload[5],
            group: payload[6],
            group_mask: payload[7],
        })
    }
}

/// Current reporting/remapping state returned by `getCidReporting`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReportingState {
    pub cid: ControlNumber,
    pub diverted: bool,
    pub persistently_diverted: bool,
    pub raw_xy: bool,
    pub force_raw_xy: bool,
    /// Remap target; `None` when the device reports `0` (control maps to itself).
    pub remap: Option<ControlNumber>,
    pub analytics_key_events: bool,
    pub raw_wheel: bool,
}

impl ReportingState {
    fn from_payload(payload: &[u8]) -> Result<Self, HidppError> {
        require_params(payload, 6, "ReprogControls.getCidReporting")?;
        let cid = ControlNumber(be_u16(payload, 0)?);
        let remap = ControlNumber(be_u16(payload, 3)?);
        Ok(Self {
            cid,
            diverted: payload[2] & 0x01 != 0,
            persistently_diverted: payload[2] & 0x04 != 0,
            raw_xy: payload[2] & 0x10 != 0,
            force_raw_xy: payload[2] & 0x40 != 0,
            remap: (remap.0 != 0).then_some(remap),
            analytics_key_events: payload[5] & 0x01 != 0,
            raw_wheel: payload[5] & 0x04 != 0,
        })
    }
}

/// Requested reporting change for `setCidReporting`.
///
/// Fields set to `None` leave the corresponding setting unchanged (the
/// device's `*-valid` bit stays clear). For `remap`, `None` sends `0`, which
/// the device interprets as "keep the current remap"; to clear a remap,
/// remap the control to its own control ID.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReportingChange {
    pub diverted: Option<bool>,
    pub persistently_diverted: Option<bool>,
    pub raw_xy: Option<bool>,
    pub force_raw_xy: Option<bool>,
    pub remap: Option<ControlNumber>,
    pub analytics_key_events: Option<bool>,
    pub raw_wheel: Option<bool>,
}

impl ReportingChange {
    fn to_payload(self, cid: ControlNumber) -> [u8; 16] {
        let mut payload = [0u8; 16];
        let [cid_hi, cid_lo] = cid.0.to_be_bytes();
        payload[0] = cid_hi;
        payload[1] = cid_lo;

        if let Some(value) = self.diverted {
            payload[2] |= 1 << 1;
            payload[2] |= u8::from(value);
        }
        if let Some(value) = self.persistently_diverted {
            payload[2] |= 1 << 3;
            payload[2] |= u8::from(value) << 2;
        }
        if let Some(value) = self.raw_xy {
            payload[2] |= 1 << 5;
            payload[2] |= u8::from(value) << 4;
        }
        if let Some(value) = self.force_raw_xy {
            payload[2] |= 1 << 7;
            payload[2] |= u8::from(value) << 6;
        }
        if let Some(remap) = self.remap {
            let [remap_hi, remap_lo] = remap.0.to_be_bytes();
            payload[3] = remap_hi;
            payload[4] = remap_lo;
        }
        if let Some(value) = self.analytics_key_events {
            payload[5] |= 1 << 1;
            payload[5] |= u8::from(value);
        }
        if let Some(value) = self.raw_wheel {
            payload[5] |= 1 << 3;
            payload[5] |= u8::from(value) << 2;
        }
        payload
    }

    /// `true` when no field would be sent, i.e. the write is a no-op.
    pub fn is_empty(&self) -> bool {
        self.diverted.is_none()
            && self.persistently_diverted.is_none()
            && self.raw_xy.is_none()
            && self.force_raw_xy.is_none()
            && self.remap.is_none()
            && self.analytics_key_events.is_none()
            && self.raw_wheel.is_none()
    }
}

/// Echo returned by `setCidReporting`; absent fields kept their previous value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReportingChangeEcho {
    pub cid: ControlNumber,
    pub change: ReportingChange,
}

impl ReportingChangeEcho {
    fn from_payload(payload: &[u8]) -> Result<Self, HidppError> {
        require_params(payload, 6, "ReprogControls.setCidReporting")?;
        let remap = ControlNumber(be_u16(payload, 3)?);
        Ok(Self {
            cid: ControlNumber(be_u16(payload, 0)?),
            change: ReportingChange {
                diverted: (payload[2] & (1 << 1) != 0).then_some(payload[2] & 1 != 0),
                persistently_diverted: (payload[2] & (1 << 3) != 0)
                    .then_some(payload[2] & (1 << 2) != 0),
                raw_xy: (payload[2] & (1 << 5) != 0).then_some(payload[2] & (1 << 4) != 0),
                force_raw_xy: (payload[2] & (1 << 7) != 0).then_some(payload[2] & (1 << 6) != 0),
                remap: (remap.0 != 0).then_some(remap),
                analytics_key_events: (payload[5] & (1 << 1) != 0).then_some(payload[5] & 1 != 0),
                raw_wheel: (payload[5] & (1 << 3) != 0).then_some(payload[5] & (1 << 2) != 0),
            },
        })
    }
}

/// Feature-level capabilities returned by `getCapabilities` (v6 firmware).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReproCapabilities {
    pub reset_all_cid_report_settings: bool,
}

/// One analytics key event entry (notification function 2).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AnalyticsKeyEvent {
    pub cid: ControlNumber,
    pub event: u8,
}

/// Raw wheel resolution returned by notification function 4.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RawWheelResolution {
    Low,
    High,
}

/// Unsolicited events emitted by feature 0x1b04.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReprogControlsEvent {
    /// Up to four currently pressed diverted controls (function 0).
    DivertedButtons([ControlNumber; 4]),
    /// Signed raw pointer movement while a raw-XY control is held (function 1).
    DivertedRawMouseXy { dx: i16, dy: i16 },
    /// Batch of analytics key events (function 2).
    AnalyticsKeyEvents([AnalyticsKeyEvent; 5]),
    /// Raw wheel movement while a raw-wheel control is held (function 4).
    DivertedRawWheel {
        resolution: RawWheelResolution,
        periods: u8,
        delta_vertical: i16,
    },
}

impl ReprogControlsEvent {
    /// Whether `cid` is reported as currently pressed by a button event.
    pub fn is_pressed(&self, cid: ControlNumber) -> bool {
        matches!(self, Self::DivertedButtons(cids) if cids.contains(&cid))
    }
}

/// Decodes a HID++ notification report for feature 0x1b04. Only reports with
/// software id 0 (device notification) for `feature_index` are decoded.
pub fn decode_notification(feature_index: u8, report: &Report) -> Option<ReprogControlsEvent> {
    if report.feature_index != feature_index || !report.is_notification() {
        return None;
    }
    let payload = report.params();
    match report.function_id() {
        0 => Some(ReprogControlsEvent::DivertedButtons([
            ControlNumber(be_u16(payload, 0).ok()?),
            ControlNumber(be_u16(payload, 2).ok()?),
            ControlNumber(be_u16(payload, 4).ok()?),
            ControlNumber(be_u16(payload, 6).ok()?),
        ])),
        1 => Some(ReprogControlsEvent::DivertedRawMouseXy {
            dx: i16::from_be_bytes([payload[0], payload[1]]),
            dy: i16::from_be_bytes([payload[2], payload[3]]),
        }),
        2 => Some(ReprogControlsEvent::AnalyticsKeyEvents([
            AnalyticsKeyEvent {
                cid: ControlNumber(be_u16(payload, 0).ok()?),
                event: payload[2],
            },
            AnalyticsKeyEvent {
                cid: ControlNumber(be_u16(payload, 3).ok()?),
                event: payload[5],
            },
            AnalyticsKeyEvent {
                cid: ControlNumber(be_u16(payload, 6).ok()?),
                event: payload[8],
            },
            AnalyticsKeyEvent {
                cid: ControlNumber(be_u16(payload, 9).ok()?),
                event: payload[11],
            },
            AnalyticsKeyEvent {
                cid: ControlNumber(be_u16(payload, 12).ok()?),
                event: payload[14],
            },
        ])),
        4 => Some(ReprogControlsEvent::DivertedRawWheel {
            resolution: if payload[0] & 0x10 == 0 {
                RawWheelResolution::Low
            } else {
                RawWheelResolution::High
            },
            periods: payload[0] & 0x0F,
            delta_vertical: i16::from_be_bytes([payload[1], payload[2]]),
        }),
        _ => None,
    }
}

/// Human-readable name for well-known control IDs (curated subset of the
/// public 0x1b04 special-keys control-ID table).
pub fn control_name(cid: ControlNumber) -> Option<&'static str> {
    Some(match cid.0 {
        0x0050 => "Left Click",
        0x0051 => "Right Click",
        0x0052 => "Middle Click",
        0x0053 => "Back",
        0x0056 => "Forward",
        0x005b => "Wheel Tilt Left",
        0x005d => "Wheel Tilt Right",
        0x00b8 => "Second Left Click",
        0x00ba => "App Switch",
        0x00bd => "Multiplatform Back",
        0x00bf => "Print Screen",
        0x00c3 => "Gesture Button",
        0x00c4 => "SmartShift",
        0x00ce => "Multiplatform Back (alternate)",
        0x00cf => "Multiplatform Forward",
        0x00d0 => "Multiplatform Gesture Button",
        0x00db => "Back (generic)",
        0x00e2 => "Backlight -",
        0x00e3 => "Backlight +",
        0x00e4 => "Previous Track",
        0x00e5 => "Play / Pause",
        0x00e6 => "Next Track",
        0x00e7 => "Mute",
        0x00e8 => "Volume Down",
        0x00e9 => "Volume Up",
        0x00ed => "DPI Change",
        0x00fd => "DPI / Mode Shift",
        _ => return None,
    })
}

/// Curated control IDs useful for remapping common mouse actions.
pub const CID_LEFT: ControlNumber = ControlNumber(0x0050);
pub const CID_RIGHT: ControlNumber = ControlNumber(0x0051);
pub const CID_MIDDLE: ControlNumber = ControlNumber(0x0052);
pub const CID_BACK: ControlNumber = ControlNumber(0x0053);
pub const CID_BACK_MULTIPLATFORM: ControlNumber = ControlNumber(0x00bd);
pub const CID_BACK_MULTIPLATFORM_ALT: ControlNumber = ControlNumber(0x00ce);
pub const CID_BACK_GENERIC: ControlNumber = ControlNumber(0x00db);
pub const CID_FORWARD: ControlNumber = ControlNumber(0x0056);
pub const CID_FORWARD_MULTIPLATFORM: ControlNumber = ControlNumber(0x00cf);
pub const CID_TILT_LEFT: ControlNumber = ControlNumber(0x005b);
pub const CID_TILT_RIGHT: ControlNumber = ControlNumber(0x005d);
pub const CID_PLAY_PAUSE: ControlNumber = ControlNumber(0x00e5);
pub const CID_PREVIOUS_TRACK: ControlNumber = ControlNumber(0x00e4);
pub const CID_NEXT_TRACK: ControlNumber = ControlNumber(0x00e6);
pub const CID_MUTE: ControlNumber = ControlNumber(0x00e7);
pub const CID_VOLUME_DOWN: ControlNumber = ControlNumber(0x00e8);
pub const CID_VOLUME_UP: ControlNumber = ControlNumber(0x00e9);
pub const CID_GESTURE: ControlNumber = ControlNumber(0x00c3);
pub const CID_MULTIPLATFORM_GESTURE: ControlNumber = ControlNumber(0x00d0);
pub const CID_DPI_CHANGE: ControlNumber = ControlNumber(0x00ed);
pub const CID_SMART_SHIFT: ControlNumber = ControlNumber(0x00c4);

/// Handler namespace for feature 0x1b04.
pub struct ReprogControls;

impl ReprogControls {
    pub const FEATURE_ID: u16 = FEATURE_ID;

    /// `getCount()`.
    pub fn get_count<T: Transport>(client: &mut HidppClient<T>) -> Result<u8, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_COUNT, &[])?;
        let params = reply.params();
        require_params(params, 1, "ReprogControls.getCount")?;
        Ok(params[0])
    }

    /// `getCidInfo(index)`.
    pub fn get_cid_info<T: Transport>(
        client: &mut HidppClient<T>,
        index: u8,
    ) -> Result<ControlRow, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_CID_INFO, &[index])?;
        ControlRow::from_payload(reply.params())
    }

    /// Enumerates every row in the control table.
    pub fn list_controls<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<Vec<ControlRow>, HidppError> {
        let count = Self::get_count(client)?;
        let mut controls = Vec::with_capacity(usize::from(count));
        for index in 0..count {
            controls.push(Self::get_cid_info(client, index)?);
        }
        Ok(controls)
    }

    /// `getCidReporting(cid)`.
    pub fn get_cid_reporting<T: Transport>(
        client: &mut HidppClient<T>,
        cid: ControlNumber,
    ) -> Result<ReportingState, HidppError> {
        let [hi, lo] = cid.0.to_be_bytes();
        let reply = client.request_feature(FEATURE_ID, FN_GET_CID_REPORTING, &[hi, lo, 0])?;
        let reporting = ReportingState::from_payload(reply.params())?;
        if reporting.cid != cid {
            return Err(HidppError::InvalidData(format!(
                "ReprogControls.getCidReporting answered for CID 0x{:04x} instead of 0x{:04x}",
                reporting.cid.0, cid.0
            )));
        }
        Ok(reporting)
    }

    /// `setCidReporting(cid, change)`.
    pub fn set_cid_reporting<T: Transport>(
        client: &mut HidppClient<T>,
        cid: ControlNumber,
        change: ReportingChange,
    ) -> Result<ReportingChangeEcho, HidppError> {
        let payload = change.to_payload(cid);
        let reply = client.request_feature(FEATURE_ID, FN_SET_CID_REPORTING, &payload)?;
        ReportingChangeEcho::from_payload(reply.params())
    }

    /// `getCapabilities()` (v6 firmware; older firmware returns an error).
    pub fn get_capabilities<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<ReproCapabilities, HidppError> {
        let reply = client.request_feature(FEATURE_ID, FN_GET_CAPABILITIES, &[])?;
        let params = reply.params();
        require_params(params, 1, "ReprogControls.getCapabilities")?;
        Ok(ReproCapabilities {
            reset_all_cid_report_settings: params[0] & 1 != 0,
        })
    }

    /// `resetAllCidReportSettings()` (v6 firmware).
    pub fn reset_all_report_settings<T: Transport>(
        client: &mut HidppClient<T>,
    ) -> Result<(), HidppError> {
        client.request_feature(FEATURE_ID, FN_RESET_ALL_REPORT_SETTINGS, &[])?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::framing::{ReportId, function_byte};
    use crate::transport::MockTransport;

    fn client<F>(handler: F) -> HidppClient<MockTransport>
    where
        F: FnMut(&Report) -> Result<Report, HidppError> + Send + 'static,
    {
        let mut client = HidppClient::new(MockTransport::new(handler), 0xFF);
        client.features_mut().insert(FEATURE_ID, 8);
        client
    }

    #[test]
    fn enumerates_control_table_and_flags() {
        let mut client = client(|req| match req.function_id() {
            FN_GET_COUNT => req.reply(&[2]),
            FN_GET_CID_INFO => {
                let index = req.params()[0];
                let mut row = [0u8; 16];
                let cid: u16 = if index == 0 { 0x0052 } else { 0x0053 };
                row[0..2].copy_from_slice(&cid.to_be_bytes());
                row[2..4].copy_from_slice(&0x1234u16.to_be_bytes());
                row[4] = 0x71; // mouse + reprogrammable + divertable + persistently divertable
                row[5] = index;
                row[6] = 1;
                row[7] = 0x03;
                row[8] = 0x03; // divertable + persistently divertable in high byte
                req.reply(&row)
            }
            _ => req.reply(&[]),
        });
        let controls = ReprogControls::list_controls(&mut client).unwrap();
        assert_eq!(controls.len(), 2);
        assert_eq!(controls[0].cid, ControlNumber(0x0052));
        assert_eq!(controls[0].task_id, TaskNumber(0x1234));
        assert_eq!(controls[0].flags.raw(), 0x0371);
        assert!(controls[0].flags.is_mouse());
        assert!(controls[0].flags.is_divertable());
        assert!(controls[0].flags.is_persistently_divertable());
        assert_eq!(controls[1].cid, ControlNumber(0x0053));
    }

    #[test]
    fn decodes_reporting_state() {
        let mut client = client(|req| {
            assert_eq!(req.function_id(), FN_GET_CID_REPORTING);
            assert_eq!(&req.params()[..2], &[0x00, 0x53]);
            let mut row = [0u8; 16];
            row[0..2].copy_from_slice(&0x0053u16.to_be_bytes());
            row[2] = 0x15; // diverted + persistently diverted + raw xy
            row[3..5].copy_from_slice(&0x0052u16.to_be_bytes());
            row[5] = 0x05; // analytics + raw wheel
            req.reply(&row)
        });
        let reporting = ReprogControls::get_cid_reporting(&mut client, CID_BACK).unwrap();
        assert!(reporting.diverted);
        assert!(reporting.persistently_diverted);
        assert!(reporting.raw_xy);
        assert!(!reporting.force_raw_xy);
        assert_eq!(reporting.remap, Some(CID_MIDDLE));
        assert!(reporting.analytics_key_events);
        assert!(reporting.raw_wheel);
    }

    #[test]
    fn set_cid_reporting_packs_valid_bits_and_remap() {
        let mut client = client(|req| {
            // Echo the request's flag bytes (valid bits included), as a device
            // does for setCidReporting.
            let mut row = [0u8; 16];
            row[0..2].copy_from_slice(&req.params()[0..2]);
            row[2] = req.params()[2];
            row[3..5].copy_from_slice(&req.params()[3..5]);
            row[5] = req.params()[5];
            req.reply(&row)
        });
        let change = ReportingChange {
            diverted: Some(true),
            remap: Some(CID_MIDDLE),
            raw_xy: Some(false),
            ..Default::default()
        };
        let echo = ReprogControls::set_cid_reporting(&mut client, CID_BACK, change).unwrap();
        let sent = client.transport().last_written().unwrap();
        assert_eq!(sent.function_id(), FN_SET_CID_REPORTING);
        let p = sent.params();
        assert_eq!(&p[0..2], &[0x00, 0x53]);
        // divert-valid (bit 1) + diverted true (bit 0); raw-xy-valid (bit 5), value 0.
        assert_eq!(p[2], 0x23);
        assert_eq!(&p[3..5], &[0x00, 0x52]);
        assert_eq!(p[5], 0);
        assert_eq!(echo.cid, CID_BACK);
        assert_eq!(echo.change.diverted, Some(true));
        assert_eq!(echo.change.remap, Some(CID_MIDDLE));
        assert_eq!(echo.change.raw_xy, Some(false));
    }

    #[test]
    fn clear_remap_uses_own_cid_and_empty_change_is_recognised() {
        assert!(ReportingChange::default().is_empty());
        let payload = ReportingChange {
            remap: Some(CID_BACK),
            ..Default::default()
        }
        .to_payload(CID_BACK);
        assert_eq!(&payload[0..2], &[0x00, 0x53]);
        assert_eq!(&payload[3..5], &[0x00, 0x53]);
        assert!(
            !ReportingChange {
                remap: Some(CID_BACK),
                ..Default::default()
            }
            .is_empty()
        );
    }

    #[test]
    fn decodes_diverted_button_notification() {
        let mut params = [0u8; 16];
        params[0..2].copy_from_slice(&0x0053u16.to_be_bytes());
        params[2..4].copy_from_slice(&0x0056u16.to_be_bytes());
        params[4..6].copy_from_slice(&0xffffu16.to_be_bytes());
        params[6..8].copy_from_slice(&0xffffu16.to_be_bytes());
        let report = Report {
            id: ReportId::Long,
            device_index: 0xFF,
            feature_index: 8,
            function_byte: function_byte(0, 0),
            params,
        };
        let event = decode_notification(8, &report).unwrap();
        assert_eq!(
            event,
            ReprogControlsEvent::DivertedButtons([
                CID_BACK,
                CID_FORWARD,
                ControlNumber(0xFFFF),
                ControlNumber(0xFFFF)
            ])
        );
        assert!(event.is_pressed(CID_BACK));
        assert!(!event.is_pressed(CID_MIDDLE));
        // Requests (software id != 0) and other feature indexes are ignored.
        assert!(decode_notification(8, &report.reply(&[]).unwrap()).is_none());
        assert!(decode_notification(9, &report).is_none());
    }

    #[test]
    fn decodes_raw_xy_and_buttons_event_layout() {
        let mut params = [0u8; 16];
        params[0..2].copy_from_slice(&(-12i16).to_be_bytes());
        params[2..4].copy_from_slice(&34i16.to_be_bytes());
        let report = Report {
            id: ReportId::Long,
            device_index: 0xFF,
            feature_index: 8,
            function_byte: function_byte(1, 0),
            params,
        };
        assert_eq!(
            decode_notification(8, &report),
            Some(ReprogControlsEvent::DivertedRawMouseXy { dx: -12, dy: 34 })
        );
        let mut params = [0u8; 16];
        params[0] = 0x13;
        params[1..3].copy_from_slice(&(-3i16).to_be_bytes());
        let report = Report {
            id: ReportId::Long,
            device_index: 0xFF,
            feature_index: 8,
            function_byte: function_byte(4, 0),
            params,
        };
        assert_eq!(
            decode_notification(8, &report),
            Some(ReprogControlsEvent::DivertedRawWheel {
                resolution: RawWheelResolution::High,
                periods: 3,
                delta_vertical: -3,
            })
        );
    }
}
//! Logitech Unifying / LIGHTSPEED / Bolt receiver support.
//!
//! A receiver exposes up to six pairing slots. HID++ 1.0 register access
//! (RAP) is performed with the receiver at device index `0xFF`; each paired
//! device is then addressed through its own slot index `1..=6` with regular
//! HID++ 2.0 traffic.
//!
//! Register layouts follow the publicly documented HID++ 1.0 receiver
//! protocol (Logitech Unifying specification, Solaar, ltunify) and the
//! OpenLogi receiver implementation; see `NOTICE.md`.

use std::time::Duration;

use crate::error::HidppError;
use crate::framing::{DEVICE_INDEX_DIRECT, Report, ReportId};
use crate::transport::Transport;

/// Highest pairing slot index supported by Logitech receivers.
pub const MAX_RECEIVER_SLOTS: u8 = 6;
/// Receiver device index used for HID++ 1.0 register access.
pub const RECEIVER_DEVICE_INDEX: u8 = DEVICE_INDEX_DIRECT;

const SUB_SET_REGISTER: u8 = 0x80;
const SUB_GET_REGISTER: u8 = 0x81;
const SUB_GET_LONG_REGISTER: u8 = 0x83;
const SUB_ERROR: u8 = 0x8F;

const REG_CONNECTIONS: u8 = 0x02;
const REG_PAIRING_INFO: u8 = 0xB5;

/// Receiver wire protocol family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReceiverProtocol {
    /// Unifying, nano and LIGHTSPEED receivers (HID++ 1.0 pairing registers).
    Unifying,
    /// Logi Bolt receiver (encrypted BLE link, different pairing registers).
    Bolt,
}

/// Known Logitech receiver USB product IDs and their protocol family.
///
/// Covers every receiver PID declared by the bundled device descriptors plus
/// the receiver identities documented by OpenLogi/Solaar.
pub const KNOWN_RECEIVERS: &[(u16, ReceiverProtocol)] = &[
    (0xc51a, ReceiverProtocol::Unifying),
    (0xc52b, ReceiverProtocol::Unifying),
    (0xc532, ReceiverProtocol::Unifying),
    (0xc534, ReceiverProtocol::Unifying),
    (0xc537, ReceiverProtocol::Unifying),
    (0xc539, ReceiverProtocol::Unifying),
    (0xc53a, ReceiverProtocol::Unifying),
    (0xc53d, ReceiverProtocol::Unifying),
    (0xc53e, ReceiverProtocol::Unifying),
    (0xc53f, ReceiverProtocol::Unifying),
    (0xc541, ReceiverProtocol::Unifying),
    (0xc545, ReceiverProtocol::Unifying),
    (0xc547, ReceiverProtocol::Unifying),
    (0xc548, ReceiverProtocol::Bolt),
    (0xc54d, ReceiverProtocol::Unifying),
];

/// Returns the receiver protocol for a Logitech USB product ID, if the PID
/// belongs to a supported receiver.
pub fn receiver_protocol(product_id: u16) -> Option<ReceiverProtocol> {
    KNOWN_RECEIVERS
        .iter()
        .find(|(pid, _)| *pid == product_id)
        .map(|(_, protocol)| *protocol)
}

/// One paired slot reported by a receiver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiverSlot {
    /// 1-based slot / HID++ device index.
    pub slot: u8,
    /// Wireless product ID stored in the pairing record.
    pub wpid: u16,
    /// Device-kind nibble reported by the receiver (2 = mouse, 1 = keyboard).
    pub kind: u8,
    /// Link encryption flag (always true for Bolt).
    pub encrypted: bool,
    /// Link established flag. Receivers store offline pairings persistently;
    /// an offline/sleeping slot must not block discovery.
    pub online: bool,
    /// Device name stored on the receiver, when readable.
    pub name: Option<String>,
}

/// Builds a stable selector identifying one receiver slot.
///
/// Direct devices keep their plain hidraw path; receiver slots use
/// `receiver:<hidraw-path>:<slot>` so every slot is a distinct switcher entry.
pub fn receiver_selector(hidraw_path: &str, slot: u8) -> String {
    format!("receiver:{hidraw_path}:{slot}")
}

/// Splits a device selector into `(hidraw node path, HID++ device index)`.
///
/// Plain paths yield `0xFF` (direct device). A malformed receiver selector is
/// returned unchanged with `0xFF`.
pub fn parse_device_selector(selector: &str) -> (&str, u8) {
    if let Some(rest) = selector.strip_prefix("receiver:")
        && let Some((path, slot)) = rest.rsplit_once(':')
        && let Ok(slot) = slot.parse::<u8>()
        && (1..=MAX_RECEIVER_SLOTS).contains(&slot)
    {
        return (path, slot);
    }
    (selector, DEVICE_INDEX_DIRECT)
}

/// `true` when the path is a receiver-slot selector.
pub fn is_receiver_selector(selector: &str) -> bool {
    parse_device_selector(selector).1 != DEVICE_INDEX_DIRECT
}

fn rap_report(sub_id: u8, address: u8, params: &[u8]) -> Report {
    let mut storage = [0u8; 16];
    let n = params.len().min(3);
    storage[..n].copy_from_slice(&params[..n]);
    Report {
        id: ReportId::Short,
        device_index: RECEIVER_DEVICE_INDEX,
        feature_index: sub_id,
        function_byte: address,
        params: storage,
    }
}

/// Maximum unrelated reports skipped while waiting for a register reply.
const MAX_RAP_SKIPS: usize = 8;

fn rap_exchange<T: Transport>(
    transport: &mut T,
    sub_id: u8,
    address: u8,
    params: &[u8],
    expected: ReportId,
    echo: Option<u8>,
) -> Result<Vec<u8>, HidppError> {
    let request = rap_report(sub_id, address, params);
    transport.write(&request)?;
    for _ in 0..MAX_RAP_SKIPS {
        if transport.is_cancelled() {
            return Err(HidppError::Cancelled);
        }
        let reply = match transport.read() {
            Ok(reply) => reply,
            Err(err) => return Err(err),
        };
        if reply.device_index != RECEIVER_DEVICE_INDEX {
            continue;
        }
        if reply.feature_index == SUB_ERROR && reply.function_byte == sub_id {
            let reply_params = reply.params();
            if reply_params.len() >= 2 && reply_params[0] == address {
                return Err(HidppError::Protocol(reply_params[1]));
            }
            continue;
        }
        if reply.feature_index == sub_id && reply.function_byte == address && reply.id == expected
        {
            let reply_params = reply.params();
            if let Some(echo_byte) = echo
                && reply_params.first().copied() != Some(echo_byte)
            {
                continue;
            }
            return Ok(reply_params.to_vec());
        }
    }
    Err(HidppError::Timeout)
}

/// Reads a 3-byte HID++ 1.0 register from the receiver.
pub fn read_short_register<T: Transport>(
    transport: &mut T,
    address: u8,
    params: [u8; 3],
) -> Result<[u8; 3], HidppError> {
    let data = rap_exchange(
        transport,
        SUB_GET_REGISTER,
        address,
        &params,
        ReportId::Short,
        None,
    )?;
    if data.len() < 3 {
        return Err(HidppError::InvalidData(
            "short register reply is shorter than 3 bytes".into(),
        ));
    }
    Ok([data[0], data[1], data[2]])
}

/// Writes a 3-byte HID++ 1.0 register on the receiver.
pub fn write_short_register<T: Transport>(
    transport: &mut T,
    address: u8,
    params: [u8; 3],
) -> Result<(), HidppError> {
    rap_exchange(
        transport,
        SUB_SET_REGISTER,
        address,
        &params,
        ReportId::Short,
        None,
    )
    .map(|_| ())
}

/// Reads a 16-byte HID++ 1.0 register; when `echo` is set only a reply echoing
/// that first data byte is accepted (required for `0xB5` sub-registers).
pub fn read_long_register<T: Transport>(
    transport: &mut T,
    address: u8,
    params: [u8; 3],
    echo: Option<u8>,
) -> Result<[u8; 16], HidppError> {
    let data = rap_exchange(
        transport,
        SUB_GET_LONG_REGISTER,
        address,
        &params,
        ReportId::Long,
        echo,
    )?;
    if data.len() < 16 {
        return Err(HidppError::InvalidData(
            "long register reply is shorter than 16 bytes".into(),
        ));
    }
    let mut out = [0u8; 16];
    out.copy_from_slice(&data[..16]);
    Ok(out)
}

/// Reads the number of paired devices from receiver register `0x02`.
pub fn count_pairings<T: Transport>(transport: &mut T) -> Result<u8, HidppError> {
    let reply = read_short_register(transport, REG_CONNECTIONS, [0, 0, 0])?;
    Ok(reply[1])
}

/// Parses a Unifying/LIGHTSPEED pairing record (`0xB5`, sub `0x20 + slot - 1`).
///
/// Layout: `[echo, dest_id, report_interval, pid_msb, pid_lsb, 0, 0,
/// device_type, ...]`.
pub fn parse_unifying_pairing_info(data: &[u8]) -> Option<(u16, u8)> {
    if data.len() < 8 {
        return None;
    }
    let wpid = u16::from_be_bytes([data[3], data[4]]);
    if wpid == 0 {
        return None;
    }
    Some((wpid, data[7] & 0x0F))
}

/// Parses a Unifying/LIGHTSPEED device name record (`0xB5`, sub `0x40 + slot - 1`).
///
/// Layout: `[echo, length, name bytes...]`.
pub fn parse_unifying_name(data: &[u8]) -> Option<String> {
    if data.len() < 2 {
        return None;
    }
    let len = usize::from(data[1]).min(data.len().saturating_sub(2)).min(14);
    if len == 0 {
        return None;
    }
    String::from_utf8(data[2..2 + len].to_vec())
        .ok()
        .map(|name| name.trim_matches('\0').trim().to_string())
        .filter(|name| !name.is_empty())
}

/// Parses a Bolt pairing record (`0xB5`, sub `0x50 + slot`).
///
/// Layout: `[echo, device_info, wpid_lo, wpid_hi, unit_id(4), ...]`.
/// Returns `(wpid, kind, encrypted, online)`.
pub fn parse_bolt_pairing_info(data: &[u8]) -> Option<(u16, u8, bool, bool)> {
    if data.len() < 4 {
        return None;
    }
    let wpid = u16::from_le_bytes([data[2], data[3]]);
    if wpid == 0 {
        return None;
    }
    let info = data[1];
    Some((
        wpid,
        info & 0x0F,
        info & (1 << 5) != 0,
        info & (1 << 6) == 0,
    ))
}

const BOLT_FIRST_CHUNK_NAME_BYTES: usize = 13;
const BOLT_SECOND_CHUNK_NAME_BYTES: usize = 14;

/// Assembles a Bolt codename from the two chunk replies of `0xB5` sub `0x60 + slot`.
///
/// First reply layout: `[echo, 0x01, length, name(13)...]`; optional second
/// reply: `[echo, 0x02, name(14)...]`.
pub fn assemble_bolt_codename(first: &[u8], second: Option<&[u8]>) -> Option<String> {
    if first.len() < 3 {
        return None;
    }
    let len = usize::from(first[2]);
    if len == 0 {
        return None;
    }
    let first_len = len.min(BOLT_FIRST_CHUNK_NAME_BYTES).min(first.len() - 3);
    let mut name = first[3..3 + first_len].to_vec();
    if let Some(second) = second
        && second.len() >= 2
        && second[1] == 0x02
        && len > BOLT_FIRST_CHUNK_NAME_BYTES
    {
        let rest = (len - BOLT_FIRST_CHUNK_NAME_BYTES)
            .min(BOLT_SECOND_CHUNK_NAME_BYTES)
            .min(second.len() - 2);
        name.extend_from_slice(&second[2..2 + rest]);
    }
    String::from_utf8(name)
        .ok()
        .map(|name| name.trim_matches('\0').trim().to_string())
        .filter(|name| !name.is_empty())
}

/// Reads one slot's pairing record. Returns `Ok(None)` when the slot is empty
/// (the receiver answers with an error for unpaired slots).
pub fn read_slot_pairing<T: Transport>(
    transport: &mut T,
    protocol: ReceiverProtocol,
    slot: u8,
) -> Result<Option<ReceiverSlot>, HidppError> {
    if !(1..=MAX_RECEIVER_SLOTS).contains(&slot) {
        return Ok(None);
    }
    match protocol {
        ReceiverProtocol::Unifying => {
            let sub = 0x20 | (slot - 1);
            let data = match read_long_register(transport, REG_PAIRING_INFO, [sub, 0, 0], Some(sub))
            {
                Ok(data) => data,
                Err(HidppError::Protocol(_)) => return Ok(None),
                Err(err) => return Err(err),
            };
            let Some((wpid, kind)) = parse_unifying_pairing_info(&data) else {
                return Ok(None);
            };
            Ok(Some(ReceiverSlot {
                slot,
                wpid,
                kind,
                encrypted: false,
                online: true,
                name: None,
            }))
        }
        ReceiverProtocol::Bolt => {
            let sub = 0x50 + slot;
            let data = match read_long_register(transport, REG_PAIRING_INFO, [sub, 0, 0], Some(sub))
            {
                Ok(data) => data,
                Err(HidppError::Protocol(_)) => return Ok(None),
                Err(err) => return Err(err),
            };
            let Some((wpid, kind, encrypted, online)) = parse_bolt_pairing_info(&data) else {
                return Ok(None);
            };
            Ok(Some(ReceiverSlot {
                slot,
                wpid,
                kind,
                encrypted,
                online,
                name: None,
            }))
        }
    }
}

/// Reads the device name stored on the receiver for `slot`.
pub fn read_slot_name<T: Transport>(
    transport: &mut T,
    protocol: ReceiverProtocol,
    slot: u8,
) -> Option<String> {
    if !(1..=MAX_RECEIVER_SLOTS).contains(&slot) {
        return None;
    }
    match protocol {
        ReceiverProtocol::Unifying => {
            let sub = 0x40 | (slot - 1);
            let data = read_long_register(transport, REG_PAIRING_INFO, [sub, 0, 0], Some(sub)).ok()?;
            parse_unifying_name(&data)
        }
        ReceiverProtocol::Bolt => {
            let sub = 0x60 + slot;
            let first = read_long_register(transport, REG_PAIRING_INFO, [sub, 0x01, 0], Some(sub))
                .ok()?;
            let second = if usize::from(first[2]) > BOLT_FIRST_CHUNK_NAME_BYTES {
                read_long_register(transport, REG_PAIRING_INFO, [sub, 0x02, 0], Some(sub)).ok()
            } else {
                None
            };
            assemble_bolt_codename(&first, second.as_ref().map(|data| data.as_slice()))
        }
    }
}

/// Sends one HID++ 2.0 root ping to `slot` and reports whether the device
/// answered within the transport timeout.
///
/// Offline or sleeping slots never answer; the caller must configure a short
/// read timeout (e.g. 100 ms) on `transport` so discovery cannot stall.
pub fn ping_slot<T: Transport>(transport: &mut T, slot: u8) -> bool {
    let software_id = 0x0F;
    let mut params = [0u8; 16];
    params[0] = 0x00;
    let request = Report {
        id: ReportId::Short,
        device_index: slot,
        feature_index: 0x00,
        function_byte: (0x1 << 4) | software_id,
        params,
    };
    if transport.write(&request).is_err() {
        return false;
    }
    for _ in 0..4 {
        if transport.is_cancelled() {
            return false;
        }
        match transport.read() {
            Ok(reply) => {
                if reply.device_index != slot {
                    continue;
                }
                if reply.feature_index == 0x00 && reply.function_byte == request.function_byte {
                    return true;
                }
                // Any error reply addressed to this slot also proves the link.
                if reply.feature_index == 0x8F || reply.feature_index == 0xFF {
                    return true;
                }
            }
            Err(_) => return false,
        }
    }
    false
}

/// Enumerates paired slots of a receiver over an already-open RAP transport,
/// filling slot names and probing each paired slot's link.
///
/// The transport should use a short read timeout so offline slots are skipped
/// quickly. Unpaired slots are omitted; paired offline slots are returned with
/// `online = false` (callers filter them out for the device switcher).
pub fn list_receiver_slots<T: Transport>(
    transport: &mut T,
    protocol: ReceiverProtocol,
) -> Result<Vec<ReceiverSlot>, HidppError> {
    let count = count_pairings(transport)?;
    if count == 0 {
        return Ok(Vec::new());
    }
    let mut slots = Vec::new();
    for slot in 1..=MAX_RECEIVER_SLOTS {
        let Some(mut entry) = read_slot_pairing(transport, protocol, slot)? else {
            continue;
        };
        entry.name = read_slot_name(transport, protocol, slot);
        // Bolt pairing records already carry the link bit; immediately after
        // wake-up it can be stale, so confirm with a short ping for both
        // protocols. Unifying records have no link bit at all.
        entry.online = entry.online && ping_slot(transport, slot);
        slots.push(entry);
    }
    Ok(slots)
}

/// Short read timeout used while probing receivers during device discovery.
pub const DISCOVERY_TIMEOUT_MS: Duration = Duration::from_millis(120);

#[cfg(target_os = "linux")]
/// Opens `path` and enumerates the receiver's paired slots with a short read
/// timeout. Returns an empty list when the node is not an accessible receiver.
pub fn probe_receiver_path(
    path: &std::path::Path,
    product_id: u16,
) -> Result<Vec<ReceiverSlot>, HidppError> {
    let Some(protocol) = receiver_protocol(product_id) else {
        return Ok(Vec::new());
    };
    let mut transport = crate::hidraw::HidrawTransport::open(path)?;
    transport.set_timeout_ms(DISCOVERY_TIMEOUT_MS.as_millis() as i32);
    list_receiver_slots(&mut transport, protocol)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transport::MockTransport;

    #[test]
    fn selector_round_trips_receiver_slot_and_leaves_direct_paths_alone() {
        assert_eq!(receiver_selector("/dev/hidraw3", 2), "receiver:/dev/hidraw3:2");
        assert_eq!(
            parse_device_selector("receiver:/dev/hidraw3:2"),
            ("/dev/hidraw3", 2)
        );
        assert!(is_receiver_selector("receiver:/dev/hidraw3:2"));
        assert_eq!(parse_device_selector("/dev/hidraw3"), ("/dev/hidraw3", 0xFF));
        assert!(!is_receiver_selector("/dev/hidraw3"));
        assert_eq!(
            parse_device_selector("receiver:/dev/hidraw3:9"),
            ("receiver:/dev/hidraw3:9", 0xFF)
        );
    }

    #[test]
    fn known_receiver_pids_map_to_unifying_or_bolt() {
        assert_eq!(receiver_protocol(0xc547), Some(ReceiverProtocol::Unifying));
        assert_eq!(receiver_protocol(0xc53a), Some(ReceiverProtocol::Unifying));
        assert_eq!(receiver_protocol(0xc539), Some(ReceiverProtocol::Unifying));
        assert_eq!(receiver_protocol(0xc548), Some(ReceiverProtocol::Bolt));
        assert_eq!(receiver_protocol(0xc099), None);
    }

    #[test]
    fn parsing_unifying_pairing_record_and_name() {
        let mut record = [0u8; 16];
        record[0] = 0x20;
        record[1] = 0x01;
        record[2] = 0x08;
        record[3] = 0x40;
        record[4] = 0x74;
        record[7] = 0x02;
        assert_eq!(parse_unifying_pairing_info(&record), Some((0x4074, 2)));

        let empty = [0u8; 16];
        assert_eq!(parse_unifying_pairing_info(&empty), None);
        assert_eq!(parse_unifying_pairing_info(&[0u8; 4]), None);

        let mut name = [0u8; 16];
        name[0] = 0x40;
        name[1] = 6;
        name[2..8].copy_from_slice(b"G502 X");
        assert_eq!(parse_unifying_name(&name).as_deref(), Some("G502 X"));
        name[1] = 200;
        assert_eq!(parse_unifying_name(&name).as_deref(), Some("G502 X"));
        name[1] = 0;
        assert_eq!(parse_unifying_name(&name), None);
    }

    #[test]
    fn parsing_bolt_pairing_record_and_codename_chunks() {
        let mut record = [0u8; 16];
        record[0] = 0x51;
        record[1] = 0x02;
        record[2] = 0x74;
        record[3] = 0x40;
        assert_eq!(
            parse_bolt_pairing_info(&record),
            Some((0x4074, 2, false, true))
        );
        record[1] = 0x40 | 0x20 | 0x02; // offline + encrypted + mouse
        assert_eq!(
            parse_bolt_pairing_info(&record),
            Some((0x4074, 2, true, false))
        );

        // Captured shape of the two MX Anywhere 3S codename replies.
        let first = b"\x61\x01\x0eMX Anywhere 3";
        let second = b"\x61\x02S\0\0\0\0\0\0\0\0\0\0\0\0\0";
        assert_eq!(
            assemble_bolt_codename(first, Some(second)).as_deref(),
            Some("MX Anywhere 3S")
        );
        assert_eq!(
            assemble_bolt_codename(first, None).as_deref(),
            Some("MX Anywhere 3")
        );
        // A short name needs no continuation chunk.
        let short = b"\x61\x01\x05Casa!";
        assert_eq!(assemble_bolt_codename(short, None).as_deref(), Some("Casa!"));
    }

    #[test]
    fn count_pairings_reads_register_0x02_byte_one() {
        let mut transport = MockTransport::new(|req| {
            assert_eq!(req.feature_index, 0x81);
            assert_eq!(req.function_byte, 0x02);
            req.reply_short(&[0x00, 0x03, 0x00])
        });
        assert_eq!(count_pairings(&mut transport).unwrap(), 3);
    }

    #[test]
    fn unifying_slot_list_decodes_pairings_names_and_offline_ping() {
        let mut transport = MockTransport::new(|req| {
            if req.feature_index == 0x81 {
                assert_eq!(req.function_byte, 0x02);
                return req.reply_short(&[0x00, 0x02, 0x00]);
            }
            if req.feature_index == 0x83 {
                assert_eq!(req.function_byte, 0xB5);
                let sub = req.params()[0];
                if (0x20..0x30).contains(&sub) {
                    let slot = (sub & 0x0f) + 1;
                    if slot > 2 {
                        return Ok(Report {
                            id: ReportId::Short,
                            device_index: 0xFF,
                            feature_index: 0x8F,
                            function_byte: 0x83,
                            params: {
                                let mut p = [0u8; 16];
                                p[0] = 0xB5;
                                p[1] = 0x08;
                                p
                            },
                        });
                    }
                    let mut data = [0u8; 16];
                    data[0] = sub;
                    data[1] = slot;
                    data[2] = 0x08;
                    data[3] = 0x40;
                    data[4] = if slot == 1 { 0x74 } else { 0x28 };
                    data[7] = 0x02;
                    return req.reply_long(&data);
                }
                if (0x40..0x50).contains(&sub) {
                    let slot = (sub & 0x0f) + 1;
                    let name = if slot == 1 { "G502 X" } else { "MX Master 3S" };
                    let mut data = [0u8; 16];
                    data[0] = sub;
                    data[1] = name.len() as u8;
                    data[2..2 + name.len()].copy_from_slice(name.as_bytes());
                    return req.reply_long(&data);
                }
                return Err(HidppError::Protocol(2));
            }
            // HID++ 2.0 ping: slot 1 answers, slot 2 is asleep/offline.
            if req.feature_index == 0x00 && req.function_byte == 0x1F {
                if req.device_index == 1 {
                    return req.reply_short(&[0x00, 0x00, 0x00]);
                }
                return Err(HidppError::Timeout);
            }
            Err(HidppError::Protocol(2))
        });
        let slots = list_receiver_slots(&mut transport, ReceiverProtocol::Unifying).unwrap();
        assert_eq!(slots.len(), 2);
        assert_eq!(slots[0].slot, 1);
        assert_eq!(slots[0].wpid, 0x4074);
        assert_eq!(slots[0].name.as_deref(), Some("G502 X"));
        assert!(slots[0].online);
        assert_eq!(slots[1].slot, 2);
        assert_eq!(slots[1].wpid, 0x4028);
        assert_eq!(slots[1].name.as_deref(), Some("MX Master 3S"));
        assert!(!slots[1].online, "offline slot must be reported as offline");
    }

    #[test]
    fn bolt_slot_list_uses_0x50_pairing_and_0x60_codename_registers() {
        let mut transport = MockTransport::new(|req| {
            if req.feature_index == 0x81 {
                return req.reply_short(&[0x00, 0x01, 0x00]);
            }
            if req.feature_index == 0x83 {
                let sub = req.params()[0];
                if sub == 0x51 {
                    let mut data = [0u8; 16];
                    data[0] = 0x51;
                    data[1] = 0x02 | (1 << 5);
                    data[2] = 0x74;
                    data[3] = 0x40;
                    return req.reply_long(&data);
                }
                if sub == 0x61 && req.params()[1] == 0x01 {
                    let mut data = [0u8; 16];
                    data[..16].copy_from_slice(b"\x61\x01\x0eMX Anywhere 3");
                    return req.reply_long(&data);
                }
                if sub == 0x61 && req.params()[1] == 0x02 {
                    let mut data = [0u8; 16];
                    data[..16].copy_from_slice(b"\x61\x02S\0\0\0\0\0\0\0\0\0\0\0\0\0");
                    return req.reply_long(&data);
                }
                return Err(HidppError::Protocol(2));
            }
            if req.feature_index == 0x00 && req.function_byte == 0x1F {
                return req.reply_short(&[0x00, 0x00, 0x00]);
            }
            Err(HidppError::Protocol(2))
        });
        let slots = list_receiver_slots(&mut transport, ReceiverProtocol::Bolt).unwrap();
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].slot, 1);
        assert_eq!(slots[0].wpid, 0x4074);
        assert!(slots[0].encrypted);
        assert!(slots[0].online);
        assert_eq!(slots[0].name.as_deref(), Some("MX Anywhere 3S"));
    }
}

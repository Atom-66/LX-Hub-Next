//! Kernel udev hotplug hint via a `NETLINK_KOBJECT_UEVENT` socket.
//!
//! The worker still polls discovery every 2 s as the authoritative fallback;
//! this monitor only wakes it early (debounced) when the kernel reports a
//! HID/input device add/remove, so new mice, Bluetooth reconnects and receiver
//! slot changes show up promptly instead of waiting for the next poll tick.
//!
//! Receiving kernel uevents may require privileges on some kernels; when the
//! socket cannot be opened or bound the monitor is simply skipped and the
//! polling fallback keeps working.

use std::sync::mpsc::Sender;
use std::thread::{self, JoinHandle};

use crate::messages::Command;

const UEVENT_GROUP: u32 = 1;

/// Parsed fields of one kernel uevent datagram.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct UeventFields {
    pub action: String,
    pub subsystem: String,
}

/// Parses the NUL-separated `KEY=VALUE` records of a kernel uevent message.
pub(crate) fn parse_uevent(data: &[u8]) -> UeventFields {
    let mut fields = UeventFields::default();
    for record in data.split(|byte| *byte == 0) {
        let Ok(text) = std::str::from_utf8(record) else {
            continue;
        };
        if let Some(action) = text.strip_prefix("ACTION=") {
            fields.action = action.to_string();
        } else if let Some(subsystem) = text.strip_prefix("SUBSYSTEM=") {
            fields.subsystem = subsystem.to_string();
        }
    }
    fields
}

/// `true` when the uevent can change the set of HID raw / input device nodes.
pub(crate) fn is_relevant_uevent(data: &[u8]) -> bool {
    let fields = parse_uevent(data);
    let action = matches!(
        fields.action.as_str(),
        "add" | "remove" | "change" | "bind" | "unbind"
    );
    let subsystem = matches!(
        fields.subsystem.as_str(),
        "hidraw" | "input" | "hid" | "usb" | "bluetooth"
    );
    action && subsystem
}

/// Spawns the kernel uevent monitor thread. Returns `None` when the socket
/// cannot be created/bound (the 2 s polling fallback remains active).
pub fn spawn_udev_monitor(tx: Sender<Command>) -> Option<JoinHandle<()>> {
    let fd = open_uevent_socket()?;
    thread::Builder::new()
        .name("lxhub-hotplug".into())
        .spawn(move || {
            let mut buffer = [0u8; 4096];
            loop {
                // SAFETY: `fd` is a valid netlink socket owned by this thread
                // and `buffer` is a valid writable slice.
                let received =
                    unsafe { libc::recv(fd, buffer.as_mut_ptr().cast(), buffer.len(), 0) };
                if received < 0 {
                    let err = std::io::Error::last_os_error();
                    match err.raw_os_error() {
                        Some(libc::EINTR) | Some(libc::EAGAIN) => {
                            continue;
                        }
                        _ => break,
                    }
                }
                let data = &buffer[..received as usize];
                if is_relevant_uevent(data) && tx.send(Command::DevicesChanged).is_err() {
                    break;
                }
            }
            // SAFETY: closing the socket we created and exclusively own.
            unsafe {
                libc::close(fd);
            }
        })
        .ok()
}

fn open_uevent_socket() -> Option<i32> {
    // SAFETY: plain socket(2) call; the returned fd is checked below and only
    // closed on error paths or by the monitor thread.
    let fd = unsafe {
        libc::socket(
            libc::AF_NETLINK,
            libc::SOCK_DGRAM | libc::SOCK_CLOEXEC,
            libc::NETLINK_KOBJECT_UEVENT,
        )
    };
    if fd < 0 {
        return None;
    }
    let timeout = libc::timeval {
        tv_sec: 1,
        tv_usec: 0,
    };
    // SAFETY: valid socket option pointers with the correct length.
    unsafe {
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_RCVTIMEO,
            (&timeout as *const libc::timeval).cast(),
            std::mem::size_of::<libc::timeval>() as libc::socklen_t,
        );
    }
    // SAFETY: sockaddr_nl is a plain C struct; zero-initialize and set fields.
    let mut address: libc::sockaddr_nl = unsafe { std::mem::zeroed() };
    address.nl_family = libc::AF_NETLINK as u16;
    address.nl_groups = UEVENT_GROUP;
    // SAFETY: `address` is a properly initialized sockaddr_nl.
    let bound = unsafe {
        libc::bind(
            fd,
            (&address as *const libc::sockaddr_nl).cast(),
            std::mem::size_of::<libc::sockaddr_nl>() as libc::socklen_t,
        )
    };
    if bound < 0 {
        // SAFETY: closing the socket on the error path.
        unsafe {
            libc::close(fd);
        }
        return None;
    }
    Some(fd)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(records: &[&str]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for record in records {
            bytes.extend_from_slice(record.as_bytes());
            bytes.push(0);
        }
        bytes
    }

    #[test]
    fn hidraw_and_input_events_are_relevant() {
        assert!(is_relevant_uevent(&message(&[
            "add@/devices/virtual/misc/uhid/0005:046D:B025.0001/hidraw/hidraw3",
            "ACTION=add",
            "DEVPATH=/devices/virtual/misc/uhid/0005:046D:B025.0001/hidraw/hidraw3",
            "SUBSYSTEM=hidraw",
        ])));
        assert!(is_relevant_uevent(&message(&[
            "remove@/devices/pci0000:00/0000:00:14.0/usb1/1-2/1-2:1.0/input/input5/event6",
            "ACTION=remove",
            "SUBSYSTEM=input",
        ])));
        assert!(is_relevant_uevent(&message(&[
            "bind@/devices/virtual/misc/uhid/0005:046D:C548.0002",
            "ACTION=bind",
            "SUBSYSTEM=hid",
        ])));
    }

    #[test]
    fn unrelated_subsystems_and_actions_are_ignored() {
        assert!(!is_relevant_uevent(&message(&[
            "add@/devices/virtual/net/lo",
            "ACTION=add",
            "SUBSYSTEM=net",
        ])));
        assert!(!is_relevant_uevent(&message(&[
            "add@/devices/x/hidraw3",
            "ACTION=online",
            "SUBSYSTEM=hidraw",
        ])));
        assert!(!is_relevant_uevent(&message(&[
            "add@/devices/x/hidraw3",
            "ACTION=add",
            "SUBSYSTEM=hwmon",
        ])));
        assert!(!is_relevant_uevent(b""));
    }

    #[test]
    fn parsing_reads_action_and_subsystem_independently_of_order() {
        let fields = parse_uevent(&message(&[
            "add@/devices/x/hidraw1",
            "SUBSYSTEM=hidraw",
            "SEQNUM=123",
            "ACTION=add",
        ]));
        assert_eq!(fields.action, "add");
        assert_eq!(fields.subsystem, "hidraw");
    }
}

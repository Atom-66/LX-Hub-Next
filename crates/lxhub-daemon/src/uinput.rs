//! Linux uinput virtual input device used to inject planned macro events.
//!
//! Macro expansion produces [`InputEvent`]s; this module forwards them to a
//! virtual mouse/keyboard device created through `/dev/uinput`. Access requires
//! either root or the generated udev rules (see [`crate::udev`]).

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::unix::io::AsRawFd;

use crate::error::{DaemonError, Result};
use crate::evdev::{EV_KEY, EV_REL, InputEvent, REL_HWHEEL, REL_WHEEL};

const UINPUT_MAX_NAME_SIZE: usize = 80;
const BUS_USB: u16 = 0x03;
/// Vendor/product used by every virtual LX-Hub-Next input device.
///
/// Deliberately *not* Logitech's `0x046d` so the macro trigger listener's
/// Logitech-node scan can never grab our own injected events. Virtual devices
/// are additionally excluded by name prefix and sysfs path.
pub const VIRTUAL_VENDOR: u16 = 0x1209;
pub const VIRTUAL_PRODUCT: u16 = 0x4c58;
const INPUT_PROP_POINTER: libc::c_int = 0x00;

const REL_X: u16 = 0x00;
const REL_Y: u16 = 0x01;
const REL_HWHEEL_HI_RES: u16 = 0x0b;
const REL_WHEEL_HI_RES: u16 = 0x0c;

/// Display name used by every virtual input device created by LX-Hub-Next.
///
/// Input capture ignores devices whose name starts with [`VIRTUAL_PREFIX`] so
/// injected macro events never feed back into the recorder or trigger listener.
pub const VIRTUAL_PREFIX: &str = "LX-Hub-Next";
/// Virtual device used for macro playback events.
pub const MACRO_DEVICE_NAME: &str = "LX-Hub-Next Macro Input";
/// Virtual device used to proxy grabbed physical mouse input.
pub const PROXY_DEVICE_NAME: &str = "LX-Hub-Next Virtual Input";

/// `UI_DEV_CREATE` ioctl request (`_IO('U', 1)`).
const UI_DEV_CREATE: u32 = 0x5501;
/// `UI_DEV_DESTROY` ioctl request (`_IO('U', 2)`).
const UI_DEV_DESTROY: u32 = 0x5502;
/// `UI_DEV_SETUP` ioctl request (`_IOW('U', 3, struct uinput_setup)`).
const UI_DEV_SETUP: u32 = 0x405c_5503;
/// `UI_SET_EVBIT` ioctl request (`_IOW('U', 100, int)`).
const UI_SET_EVBIT: u32 = 0x4004_5564;
/// `UI_SET_KEYBIT` ioctl request (`_IOW('U', 101, int)`).
const UI_SET_KEYBIT: u32 = 0x4004_5565;
/// `UI_SET_RELBIT` ioctl request (`_IOW('U', 102, int)`).
const UI_SET_RELBIT: u32 = 0x4004_5566;
/// `UI_SET_PROPBIT` ioctl request (`_IOW('U', 110, int)`).
const UI_SET_PROPBIT: u32 = 0x4004_556e;

/// `struct input_id` from the kernel uinput ABI.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
struct InputId {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
}

/// `struct uinput_setup` from the kernel uinput ABI.
#[repr(C)]
struct UinputSetup {
    id: InputId,
    name: [libc::c_char; UINPUT_MAX_NAME_SIZE],
    ff_effects_max: u32,
}

fn last_os() -> DaemonError {
    DaemonError::Uinput(std::io::Error::last_os_error().to_string())
}

fn ioctl_bits(fd: libc::c_int, request: u32, value: libc::c_int) -> Result<()> {
    let rc = unsafe { libc::ioctl(fd, request as libc::c_ulong, value) };
    if rc < 0 {
        return Err(last_os());
    }
    Ok(())
}

/// Copies `name` into a null-terminated, 80-byte kernel name buffer.
fn c_name(name: &str) -> [libc::c_char; UINPUT_MAX_NAME_SIZE] {
    let mut buf = [0 as libc::c_char; UINPUT_MAX_NAME_SIZE];
    for (slot, byte) in buf.iter_mut().zip(name.as_bytes().iter()).take(79) {
        *slot = *byte as libc::c_char;
    }
    buf
}

/// A virtual input device created through `/dev/uinput`.
pub struct UinputDevice {
    file: File,
    name: String,
    destroyed: bool,
}

/// Checks whether `/dev/uinput` can be opened without creating a device.
pub fn probe_uinput() -> Result<()> {
    OpenOptions::new()
        .write(true)
        .open("/dev/uinput")
        .map(|_| ())
        .map_err(|e| DaemonError::Uinput(format!("open /dev/uinput: {e}")))
}

impl UinputDevice {
    /// Creates a virtual mouse/keyboard device with the given display name.
    pub fn create(name: &str) -> Result<Self> {
        let file = OpenOptions::new()
            .write(true)
            .open("/dev/uinput")
            .map_err(|e| DaemonError::Uinput(format!("open /dev/uinput: {e}")))?;
        let fd = file.as_raw_fd();

        ioctl_bits(fd, UI_SET_EVBIT, EV_KEY as libc::c_int)?;
        ioctl_bits(fd, UI_SET_EVBIT, EV_REL as libc::c_int)?;
        // Declare the full Linux key/button range so macros can replay any key,
        // mouse button or media key and the input proxy can forward them.
        for key in 1..=0x2ffu16 {
            ioctl_bits(fd, UI_SET_KEYBIT, key as libc::c_int)?;
        }
        for rel in [
            REL_X,
            REL_Y,
            REL_HWHEEL,
            REL_WHEEL,
            REL_HWHEEL_HI_RES,
            REL_WHEEL_HI_RES,
        ] {
            ioctl_bits(fd, UI_SET_RELBIT, rel as libc::c_int)?;
        }
        match unsafe { libc::ioctl(fd, UI_SET_PROPBIT as libc::c_ulong, INPUT_PROP_POINTER) } {
            rc if rc < 0 => return Err(last_os()),
            _ => {}
        }

        let setup = UinputSetup {
            id: InputId {
                bustype: BUS_USB,
                vendor: VIRTUAL_VENDOR,
                product: VIRTUAL_PRODUCT,
                version: 1,
            },
            name: c_name(name),
            ff_effects_max: 0,
        };
        let rc = unsafe {
            libc::ioctl(
                fd,
                UI_DEV_SETUP as libc::c_ulong,
                &setup as *const UinputSetup,
            )
        };
        if rc < 0 {
            return Err(last_os());
        }
        let rc = unsafe { libc::ioctl(fd, UI_DEV_CREATE as libc::c_ulong) };
        if rc < 0 {
            return Err(last_os());
        }

        Ok(Self {
            file,
            name: name.to_string(),
            destroyed: false,
        })
    }

    /// The display name of the virtual device.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Writes a batch of events to the virtual device.
    pub fn emit(&mut self, events: &[InputEvent]) -> Result<()> {
        let mut raw: Vec<libc::input_event> = Vec::with_capacity(events.len());
        for event in events {
            // SAFETY: `input_event` is a plain-old-data kernel struct.
            let mut ev: libc::input_event = unsafe { std::mem::zeroed() };
            ev.type_ = event.ev_type;
            ev.code = event.code;
            ev.value = event.value;
            raw.push(ev);
        }
        let slice = raw.as_slice();
        let bytes = unsafe {
            std::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), std::mem::size_of_val(slice))
        };
        self.file
            .write_all(bytes)
            .map_err(|e| DaemonError::Uinput(format!("write events: {e}")))
    }

    /// Writes raw `(type, code, value)` triples to the virtual device.
    ///
    /// Used by the input proxy to forward the physical mouse's movement, wheel
    /// and button stream without filtering.
    pub fn emit_raw(&mut self, events: &[(u16, u16, i32)]) -> Result<()> {
        let mut raw: Vec<libc::input_event> = Vec::with_capacity(events.len());
        for &(ev_type, code, value) in events {
            // SAFETY: `input_event` is a plain-old-data kernel struct.
            let mut ev: libc::input_event = unsafe { std::mem::zeroed() };
            ev.type_ = ev_type;
            ev.code = code;
            ev.value = value;
            raw.push(ev);
        }
        let slice = raw.as_slice();
        let bytes = unsafe {
            std::slice::from_raw_parts(slice.as_ptr().cast::<u8>(), std::mem::size_of_val(slice))
        };
        self.file
            .write_all(bytes)
            .map_err(|e| DaemonError::Uinput(format!("write events: {e}")))
    }

    /// Destroys the virtual device. Subsequent calls are no-ops.
    pub fn destroy(&mut self) -> Result<()> {
        if self.destroyed {
            return Ok(());
        }
        self.destroyed = true;
        let rc = unsafe { libc::ioctl(self.file.as_raw_fd(), UI_DEV_DESTROY as libc::c_ulong) };
        if rc < 0 {
            return Err(last_os());
        }
        Ok(())
    }
}

impl Drop for UinputDevice {
    fn drop(&mut self) {
        let _ = self.destroy();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn abi_layout_and_ioctl_numbers_match_the_kernel() {
        assert_eq!(std::mem::size_of::<InputId>(), 8);
        assert_eq!(std::mem::size_of::<UinputSetup>(), 92);
        assert_eq!(UI_DEV_CREATE, 0x5501);
        assert_eq!(UI_DEV_DESTROY, 0x5502);
        assert_eq!(UI_DEV_SETUP, 0x405c_5503);
        assert_eq!(UI_SET_EVBIT, 0x4004_5564);
        assert_eq!(UI_SET_KEYBIT, 0x4004_5565);
        assert_eq!(UI_SET_RELBIT, 0x4004_5566);
        assert_eq!(UI_SET_PROPBIT, 0x4004_556e);
    }

    #[test]
    fn virtual_devices_never_impersonate_logitech_hardware() {
        assert_ne!(VIRTUAL_VENDOR, 0x046d);
        assert!(!VIRTUAL_PRODUCT.eq(&0xc548));
        assert_eq!(VIRTUAL_PREFIX, "LX-Hub-Next");
        assert!(MACRO_DEVICE_NAME.starts_with(VIRTUAL_PREFIX));
        assert!(PROXY_DEVICE_NAME.starts_with(VIRTUAL_PREFIX));
    }

    #[test]
    fn c_name_truncates_and_null_terminates() {
        let short = c_name("lxhub");
        assert_eq!(short[0], b'l' as libc::c_char);
        assert_eq!(short[4], b'b' as libc::c_char);
        assert_eq!(short[5], 0);
        let buf = c_name(&"x".repeat(200));
        assert_eq!(buf[78], b'x' as libc::c_char);
        assert_eq!(buf[79], 0);
    }
}

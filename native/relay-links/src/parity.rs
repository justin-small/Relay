//! Mark and space ("stick") parity, which the serial library does not offer: the port is opened with no parity and then told
//! to hold the parity bit at one or zero. Linux has a termios flag for it and Windows a field of the port's settings; other
//! systems cannot (the app's Python library refuses them there too).

#[cfg(target_os = "linux")]
mod os {
    use std::fs::{File, OpenOptions};
    use std::os::unix::fs::OpenOptionsExt;

    use rustix::fs::OFlags;
    use rustix::termios::{tcgetattr, tcsetattr, ControlModes, OptionalActions};
    use tokio_serial::SerialStream;

    /// The serial library takes the port for itself, so the second handle that sets the flag is opened before it. The
    /// settings belong to the device, so either handle sets them.
    pub struct Stick(File);

    impl Stick {
        pub fn prepare(device: &str) -> Option<Self> {
            let flags = (OFlags::NOCTTY | OFlags::NONBLOCK).bits() as i32;
            OpenOptions::new().read(true).write(true).custom_flags(flags).open(device).ok().map(Self)
        }

        /// Call after the library has configured the port.
        pub fn apply(&self, _port: &SerialStream, mark: bool) -> bool {
            let Ok(mut t) = tcgetattr(&self.0) else { return false };
            t.control_modes |= ControlModes::PARENB | ControlModes::CMSPAR;
            t.control_modes.set(ControlModes::PARODD, mark);
            tcsetattr(&self.0, OptionalActions::Now, &t).is_ok()
        }
    }
}

#[cfg(windows)]
mod os {
    use std::os::windows::io::AsRawHandle;

    use tokio_serial::SerialStream;
    use windows_sys::Win32::Devices::Communication::{GetCommState, SetCommState, DCB, MARKPARITY, SPACEPARITY};

    pub struct Stick;

    impl Stick {
        pub fn prepare(_device: &str) -> Option<Self> {
            Some(Self)
        }

        /// Call after the library has configured the port.
        #[allow(unsafe_code, reason = "the Win32 port settings have no safe wrapper")]
        pub fn apply(&self, port: &SerialStream, mark: bool) -> bool {
            let handle = port.as_raw_handle();
            // SAFETY: a DCB is plain numbers, so all zeroes is a valid value; `DCBlength` is then set as the API asks.
            let mut dcb: DCB = unsafe { std::mem::zeroed() };
            dcb.DCBlength = std::mem::size_of::<DCB>() as u32;
            // SAFETY: `handle` is the open port `port` owns for the length of this call, and `dcb` outlives both calls.
            if unsafe { GetCommState(handle.cast(), &raw mut dcb) } == 0 {
                return false;
            }
            dcb.Parity = if mark { MARKPARITY } else { SPACEPARITY };
            dcb._bitfield |= 1 << 1; // fParity
            // SAFETY: as above; `dcb` is what the port just reported, with the parity changed.
            unsafe { SetCommState(handle.cast(), &raw const dcb) != 0 }
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod os {
    use tokio_serial::SerialStream;

    pub struct Stick;

    impl Stick {
        pub fn prepare(_device: &str) -> Option<Self> {
            None
        }

        pub fn apply(&self, _port: &SerialStream, _mark: bool) -> bool {
            false
        }
    }
}

pub(crate) use os::Stick;

/// Whether this system can hold the parity bit.
pub const STICK_PARITY: bool = cfg!(any(target_os = "linux", windows));

//! Every program the helper starts is made here. The helper has no console window on Windows, so a child would otherwise
//! flash its own over the show, and Live's `status` is asked every couple of seconds.

use std::ffi::OsStr;
use std::process::Command;

/// Windows' `CREATE_NO_WINDOW`.
#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// `Command::new`, without a console window on Windows.
pub(crate) fn hidden(program: impl AsRef<OsStr>) -> Command {
    #[cfg_attr(not(windows), expect(unused_mut, reason = "only Windows sets a creation flag"))]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

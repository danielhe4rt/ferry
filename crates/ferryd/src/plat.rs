//! The few questions ferryd asks the desktop that Hyprland IPC answers on Linux and Win32 on
//! Windows: where the cursor is, and whether it can be read at all.

use std::time::Duration;

use ferry_hypr_ipc::Instance;

/// Whether this machine can read (and nudge) its cursor: with Hyprland IPC on Linux,
/// always on Windows.
pub fn can_read_cursor(ipc: &Option<Instance>) -> bool {
    cfg!(windows) || ipc.is_some()
}

/// The cursor, local logical; `None` when it cannot be read.
pub async fn cursor(ipc: Option<Instance>, timeout: Duration) -> Option<(f64, f64)> {
    #[cfg(windows)]
    {
        let _ = (ipc, timeout);
        ferry_win::screen::cursor().map(|(x, y)| (f64::from(x), f64::from(y)))
    }
    #[cfg(unix)]
    {
        match ipc {
            Some(ipc) => crate::ctl::cursor_pos(&ipc, timeout).await,
            None => None,
        }
    }
}

/// This machine's host name, for the default peer name.
pub fn hostname() -> Option<String> {
    #[cfg(windows)]
    {
        std::env::var("COMPUTERNAME").ok().filter(|s| !s.is_empty())
    }
    #[cfg(unix)]
    {
        let uname = rustix::system::uname();
        uname.nodename().to_str().ok().map(str::to_owned)
    }
}

/// The user id the socket admits. Windows has no uid: the pipe's DACL admits this user.
pub fn uid() -> u32 {
    #[cfg(windows)]
    {
        0
    }
    #[cfg(unix)]
    {
        rustix::process::getuid().as_raw()
    }
}

//! Is this session's desktop the one the user sees? The Windows counterpart of the hyprlock
//! check: while the workstation is locked, or the secure desktop (UAC, Ctrl+Alt+Del) is up,
//! low-level hooks see nothing and `SendInput` is refused, so ferry must not start a crossing
//! and must end any it runs.

use windows_sys::Win32::System::StationsAndDesktops::{
    CloseDesktop, DESKTOP_READOBJECTS, GetUserObjectInformationW, OpenInputDesktop, UOI_NAME,
};

/// The input desktop's name: `Default` for the user's desktop, `Winlogon` while locked or at
/// Ctrl+Alt+Del, `Screen-saver` for a secure screen saver. `None`: it cannot be opened, which
/// is itself what a locked session looks like from a user process.
pub fn input_desktop() -> Option<String> {
    // SAFETY: OpenInputDesktop returns an owned handle or null; it is closed below.
    let desk = unsafe { OpenInputDesktop(0, 0, DESKTOP_READOBJECTS) };
    if desk.is_null() {
        return None;
    }
    let mut buf = [0u16; 128];
    let mut needed = 0u32;
    // SAFETY: the buffer and its size in bytes.
    let ok = unsafe {
        GetUserObjectInformationW(
            desk,
            UOI_NAME,
            buf.as_mut_ptr().cast(),
            (buf.len() * 2) as u32,
            &mut needed,
        )
    };
    // SAFETY: the handle from OpenInputDesktop above.
    unsafe {
        CloseDesktop(desk);
    }
    if ok == 0 {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

/// True while the user's own desktop has the input.
pub fn unlocked() -> bool {
    input_desktop().is_some_and(|n| n.eq_ignore_ascii_case("Default"))
}

/// The keyboard's repeat delay (Control Panel → Keyboard), in ms: 250, 500, 750 or 1000.
pub fn repeat_delay_ms() -> Option<u32> {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SPI_GETKEYBOARDDELAY, SystemParametersInfoW,
    };
    let mut index: u32 = 0;
    // SAFETY: SPI_GETKEYBOARDDELAY writes one u32 to the pointer.
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETKEYBOARDDELAY,
            0,
            (&mut index as *mut u32).cast(),
            0,
        )
    };
    (ok != 0).then(|| 250 * (index.min(3) + 1))
}

/// Holds a named mutex for the life of the process: the first caller gets `Some`, a second
/// instance of the same program `None`.
pub struct SingleInstance(windows_sys::Win32::Foundation::HANDLE);

// SAFETY: the handle is only closed on drop; a mutex handle may move between threads.
unsafe impl Send for SingleInstance {}

impl SingleInstance {
    pub fn acquire(name: &str) -> Option<Self> {
        use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
        use windows_sys::Win32::System::Threading::CreateMutexW;
        let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: a NUL-terminated name; the handle is closed on drop.
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 0, wide.as_ptr());
            if h.is_null() {
                return None;
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                windows_sys::Win32::Foundation::CloseHandle(h);
                return None;
            }
            Some(Self(h))
        }
    }
}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        // SAFETY: the handle from CreateMutexW.
        unsafe {
            windows_sys::Win32::Foundation::CloseHandle(self.0);
        }
    }
}

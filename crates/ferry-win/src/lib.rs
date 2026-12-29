//! ferry's Windows backends. Everything here is `cfg(windows)`; on other systems the crate is
//! empty, so the workspace still builds everywhere.
//!
//! | Module | Replaces on Linux |
//! |---|---|
//! | [`keys`] | evdev codes straight from EIS / to the virtual keyboard |
//! | [`hook`] | the InputCapture portal + EIS (barriers, activation, captured input) |
//! | [`inject`] | ferry-inject's virtual pointer and keyboard |
//! | [`screen`] | Hyprland IPC `monitors`, `cursorpos`, warp |
//! | [`session`] | the IPC lock check (hyprlock) |
//! | [`keymap`] | the EIS keymap (an XKB text the Linux peers compile) |
//! | [`pipe`] | ferryd's Unix socket: the private named pipe and its blocking client |
//!
#![cfg_attr(not(windows), allow(unused))]

#[cfg(windows)]
pub mod clipboard;
#[cfg(windows)]
pub mod hook;
#[cfg(windows)]
pub mod inject;
#[cfg(windows)]
pub mod keymap;
pub mod keys;
#[cfg(windows)]
pub mod pipe;
#[cfg(windows)]
pub mod screen;
#[cfg(windows)]
pub mod session;

/// A monotonic clock in µs (QueryPerformanceCounter): the clock ferryd's `Micros` and the
/// hook's key times share on Windows.
#[cfg(windows)]
pub fn monotonic_us() -> u64 {
    use windows_sys::Win32::System::Performance::{
        QueryPerformanceCounter, QueryPerformanceFrequency,
    };
    let (mut c, mut f) = (0i64, 0i64);
    // SAFETY: plain out pointers.
    unsafe {
        QueryPerformanceCounter(&mut c);
        QueryPerformanceFrequency(&mut f);
    }
    if f <= 0 {
        return 0;
    }
    let (c, f) = (c as u128, f as u128);
    (c * 1_000_000 / f) as u64
}

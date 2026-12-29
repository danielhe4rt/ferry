//! Injection with `SendInput`: what a Windows target types and points with.
//!
//! Keys go as scancodes (Windows applies its own layout to them, the source's keymap is not
//! needed), the pointer as absolute positions on the virtual desktop, wheel as 120ths of a
//! notch. Every event is marked with [`FERRY_TAG`] in `dwExtraInfo`, so this machine's own
//! capture hook can tell ferry's input from the user's.

use std::mem::size_of;

use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT, KEYEVENTF_EXTENDEDKEY,
    KEYEVENTF_KEYUP, KEYEVENTF_SCANCODE, MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL,
    MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP, MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP,
    MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN, MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK,
    MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN, MOUSEEVENTF_XUP, MOUSEINPUT, SendInput, VK_PAUSE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetSystemMetrics, SM_CXVIRTUALSCREEN, SM_CYVIRTUALSCREEN, SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN,
    XBUTTON1, XBUTTON2,
};

use crate::keys::{self, BTN_EXTRA, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, BTN_SIDE, KEY_PAUSE};

/// `dwExtraInfo` of every event ferry injects ("FERY").
pub const FERRY_TAG: usize = 0x4645_5259;

#[derive(Debug, thiserror::Error)]
pub enum InjectError {
    #[error("SendInput was refused (the secure desktop, or a window of higher integrity)")]
    Refused,
    #[error("evdev code {0} has no Windows scancode")]
    Unmapped(u16),
}

fn send(inputs: &[INPUT]) -> Result<(), InjectError> {
    // SAFETY: a slice of fully initialised INPUTs and their size.
    let n = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            size_of::<INPUT>() as i32,
        )
    };
    if n as usize == inputs.len() {
        Ok(())
    } else {
        Err(InjectError::Refused)
    }
}

fn mouse(dx: i32, dy: i32, data: i32, flags: u32) -> INPUT {
    mouse_tagged(dx, dy, data, flags, FERRY_TAG)
}

fn mouse_tagged(dx: i32, dy: i32, data: i32, flags: u32, tag: usize) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: data as u32,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: tag,
            },
        },
    }
}

fn key_input(vk: u16, scan: u16, flags: u32) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: FERRY_TAG,
            },
        },
    }
}

/// The virtual screen: `(left, top, width, height)`.
fn virtual_screen() -> (i32, i32, i32, i32) {
    // SAFETY: plain queries.
    unsafe {
        (
            GetSystemMetrics(SM_XVIRTUALSCREEN),
            GetSystemMetrics(SM_YVIRTUALSCREEN),
            GetSystemMetrics(SM_CXVIRTUALSCREEN).max(1),
            GetSystemMetrics(SM_CYVIRTUALSCREEN).max(1),
        )
    }
}

/// The pointer to `(x, y)`, virtual-screen pixels.
pub fn motion_abs(x: f64, y: f64) -> Result<(), InjectError> {
    let (left, top, w, h) = virtual_screen();
    // Absolute coordinates are 0..=65535 across the virtual desktop, to the pixel centre.
    let nx = (((x - f64::from(left)) * 65536.0) / f64::from(w)).round() as i32;
    let ny = (((y - f64::from(top)) * 65536.0) / f64::from(h)).round() as i32;
    send(&[mouse(
        nx.clamp(0, 65535),
        ny.clamp(0, 65535),
        0,
        MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE | MOUSEEVENTF_VIRTUALDESK,
    )])
}

/// `dwExtraInfo` of a `ferry go` nudge: injected, but the capture hook treats it as the
/// user's motion, so it can push through a barrier.
pub const NUDGE_TAG: usize = 0x4E55_4447;

/// Warp to `(x, y)`, then one relative motion of `(dx, dy)` the capture hook sees as a push.
pub fn nudge(x: f64, y: f64, dx: f64, dy: f64) -> Result<(), InjectError> {
    if !crate::screen::warp(x.round() as i32, y.round() as i32) {
        return Err(InjectError::Refused);
    }
    send(&[mouse_tagged(
        dx.round() as i32,
        dy.round() as i32,
        0,
        MOUSEEVENTF_MOVE,
        NUDGE_TAG,
    )])
}

/// A pointer button, evdev `BTN_*`.
pub fn button(code: u16, pressed: bool) -> Result<(), InjectError> {
    let (flags, data) = match (code, pressed) {
        (BTN_LEFT, true) => (MOUSEEVENTF_LEFTDOWN, 0),
        (BTN_LEFT, false) => (MOUSEEVENTF_LEFTUP, 0),
        (BTN_RIGHT, true) => (MOUSEEVENTF_RIGHTDOWN, 0),
        (BTN_RIGHT, false) => (MOUSEEVENTF_RIGHTUP, 0),
        (BTN_MIDDLE, true) => (MOUSEEVENTF_MIDDLEDOWN, 0),
        (BTN_MIDDLE, false) => (MOUSEEVENTF_MIDDLEUP, 0),
        (BTN_SIDE, true) => (MOUSEEVENTF_XDOWN, i32::from(XBUTTON1)),
        (BTN_SIDE, false) => (MOUSEEVENTF_XUP, i32::from(XBUTTON1)),
        (BTN_EXTRA, true) => (MOUSEEVENTF_XDOWN, i32::from(XBUTTON2)),
        (BTN_EXTRA, false) => (MOUSEEVENTF_XUP, i32::from(XBUTTON2)),
        _ => return Err(InjectError::Unmapped(code)),
    };
    send(&[mouse(0, 0, data, flags)])
}

/// Wheel: `amount120` in 120ths of a notch. Positive is down / right on the wire (evdev REL
/// direction for `axis_value`), Windows' `WHEEL_DELTA` is positive up; the caller passes
/// ferry's sign and this flips it for the vertical axis.
pub fn scroll(horizontal: bool, amount120: i32) -> Result<(), InjectError> {
    if amount120 == 0 {
        return Ok(());
    }
    if horizontal {
        send(&[mouse(0, 0, amount120, MOUSEEVENTF_HWHEEL)])
    } else {
        send(&[mouse(0, 0, -amount120, MOUSEEVENTF_WHEEL)])
    }
}

/// A key, evdev code.
pub fn key(code: u16, pressed: bool) -> Result<(), InjectError> {
    let up = if pressed { 0 } else { KEYEVENTF_KEYUP };
    if code == KEY_PAUSE {
        return send(&[key_input(VK_PAUSE, 0, up)]);
    }
    let s = keys::from_evdev(code).ok_or(InjectError::Unmapped(code))?;
    let ext = if s.extended { KEYEVENTF_EXTENDEDKEY } else { 0 };
    send(&[key_input(0, s.code, KEYEVENTF_SCANCODE | ext | up)])
}

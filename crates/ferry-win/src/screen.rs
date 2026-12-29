//! Monitors and the cursor, in Windows virtual-screen pixels.
//!
//! The process is per-monitor DPI aware (v2), so every coordinate here is a physical pixel of
//! the virtual screen. ferry calls these "local logical": the Windows peer reports its
//! monitors with scale 1 and the shared layout places them in pixels.

use std::mem::size_of;

use windows_sys::Win32::Foundation::{LPARAM, POINT, RECT};
use windows_sys::Win32::Graphics::Gdi::{
    DISPLAY_DEVICEW, EnumDisplayDevicesW, EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR,
    MONITORINFO, MONITORINFOEXW,
};
use windows_sys::Win32::UI::HiDpi::{
    DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForMonitor, MDT_EFFECTIVE_DPI,
    SetProcessDpiAwarenessContext,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetCursorPos, SetCursorPos};
use windows_sys::core::BOOL;

/// One monitor of this machine.
#[derive(Debug, Clone, PartialEq)]
pub struct Monitor {
    /// `\\.\DISPLAY1`: stable while the monitor stays on the same output.
    pub name: String,
    /// The monitor's name and device id, ferry's identity for a monitor across re-plugs.
    pub description: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    /// Windows' own scale (effective DPI / 96), for display only.
    pub scale: f32,
    pub primary: bool,
}

/// Coordinates from here on are physical pixels. Call once, first thing in `main`. A second
/// call (or a manifest that already set it) fails harmlessly.
pub fn set_dpi_aware() {
    // SAFETY: a process-wide setting with a constant argument.
    unsafe {
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
}

fn wide_to_string(w: &[u16]) -> String {
    let end = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..end])
}

unsafe extern "system" fn collect(hmon: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    // SAFETY: `data` is the `&mut Vec<HMONITOR>` passed to EnumDisplayMonitors below, alive
    // for the whole enumeration.
    let list = unsafe { &mut *(data as *mut Vec<HMONITOR>) };
    list.push(hmon);
    1
}

/// Every active monitor, primary first.
pub fn monitors() -> Vec<Monitor> {
    let mut handles: Vec<HMONITOR> = Vec::new();
    // SAFETY: the callback only pushes into `handles`, which outlives the call.
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(collect),
            &mut handles as *mut Vec<HMONITOR> as LPARAM,
        );
    }
    let mut out = Vec::new();
    for h in handles {
        // SAFETY: MONITORINFOEXW with cbSize set, as GetMonitorInfoW requires.
        let mut info: MONITORINFOEXW = unsafe { std::mem::zeroed() };
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let ok =
            unsafe { GetMonitorInfoW(h, &mut info as *mut MONITORINFOEXW as *mut MONITORINFO) };
        if ok == 0 {
            continue;
        }
        let r = info.monitorInfo.rcMonitor;
        let name = wide_to_string(&info.szDevice);
        let (mut dpi_x, mut dpi_y) = (96u32, 96u32);
        // SAFETY: valid monitor handle and out pointers.
        unsafe {
            GetDpiForMonitor(h, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
        }
        out.push(Monitor {
            description: describe(&info.szDevice).unwrap_or_else(|| name.clone()),
            name,
            x: r.left,
            y: r.top,
            width: r.right - r.left,
            height: r.bottom - r.top,
            scale: dpi_x as f32 / 96.0,
            primary: info.monitorInfo.dwFlags & 1 != 0, // MONITORINFOF_PRIMARY
        });
    }
    out.sort_by_key(|m| (!m.primary, m.x, m.y));
    out
}

/// The display device's monitor: "Dell U2720Q (MONITOR\DELA0B1\{...}\0001)".
fn describe(device: &[u16]) -> Option<String> {
    // SAFETY: DISPLAY_DEVICEW with cb set; `device` is the NUL-terminated adapter name.
    let mut dd: DISPLAY_DEVICEW = unsafe { std::mem::zeroed() };
    dd.cb = size_of::<DISPLAY_DEVICEW>() as u32;
    let ok = unsafe { EnumDisplayDevicesW(device.as_ptr(), 0, &mut dd, 0) };
    if ok == 0 {
        return None;
    }
    let string = wide_to_string(&dd.DeviceString);
    let id = wide_to_string(&dd.DeviceID);
    let id = id.split('\\').nth(1).unwrap_or(&id).to_owned();
    Some(if id.is_empty() {
        string
    } else {
        format!("{string} {id}")
    })
}

/// The cursor, virtual-screen pixels.
pub fn cursor() -> Option<(i32, i32)> {
    let mut p = POINT { x: 0, y: 0 };
    // SAFETY: valid out pointer.
    let ok = unsafe { GetCursorPos(&mut p) };
    (ok != 0).then_some((p.x, p.y))
}

/// Moves the cursor. Fails on the secure desktop (UAC, lock screen).
pub fn warp(x: i32, y: i32) -> bool {
    // SAFETY: plain call.
    unsafe { SetCursorPos(x, y) != 0 }
}

/// The bounding box of all monitors: `(left, top, right, bottom)`, exclusive right/bottom.
pub fn virtual_bounds(mons: &[Monitor]) -> (i32, i32, i32, i32) {
    let mut b = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    for m in mons {
        b.0 = b.0.min(m.x);
        b.1 = b.1.min(m.y);
        b.2 = b.2.max(m.x + m.width);
        b.3 = b.3.max(m.y + m.height);
    }
    if mons.is_empty() { (0, 0, 0, 0) } else { b }
}

//! Capture on Windows: what the InputCapture portal and EIS do on Hyprland, done with
//! low-level hooks and Raw Input on a thread of its own.
//!
//! | Portal / EIS | Here |
//! |---|---|
//! | `SetPointerBarriers` | [`Cmd::SetBarriers`]: whole-edge lines, checked against the cursor |
//! | `Activated` | the cursor sits on a barrier's edge and Raw Input reports a push through it |
//! | EIS `start_emulating` and the input that follows | [`Input`]: the hooks swallow every key, button, wheel and motion and report them |
//! | `Release(pos)` / `Deactivated` | [`Cmd::Release`]: the hooks let input through again, the cursor goes to `pos` |
//!
//! **While captured** the cursor is parked in the middle of the monitor it crossed from, and
//! every mouse move the hook sees is reported as its offset from that point, then swallowed,
//! so the cursor never moves. The offset is what Windows would have moved the cursor by:
//! the user's pointer speed and acceleration apply, as on Hyprland.
//!
//! **Fail-safe.** The escape chord (Win+Ctrl+Esc) ends a capture inside the hook, without
//! waiting for anyone. A capture also ends when the input desktop stops being the user's
//! (lock screen, UAC, Ctrl+Alt+Del): the hooks see nothing there.
//!
//! Every event ferry itself injects ([`crate::inject::FERRY_TAG`]) is ignored.

use std::cell::RefCell;
use std::collections::{BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    VK_CONTROL, VK_ESCAPE, VK_LWIN, VK_NUMLOCK, VK_PAUSE, VK_RWIN,
};
use windows_sys::Win32::UI::Input::{
    GetRawInputData, HRAWINPUT, MOUSE_MOVE_ABSOLUTE, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RID_INPUT, RIDEV_INPUTSINK, RIM_TYPEMOUSE, RegisterRawInputDevices,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HHOOK,
    HWND_MESSAGE, KBDLLHOOKSTRUCT, KillTimer, LLKHF_EXTENDED, LLKHF_UP, MSG, MSLLHOOKSTRUCT,
    PostThreadMessageW, RegisterClassW, SetTimer, SetWindowsHookExW, TranslateMessage,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WH_MOUSE_LL, WM_APP, WM_INPUT, WM_LBUTTONDOWN,
    WM_LBUTTONUP, WM_MBUTTONDOWN, WM_MBUTTONUP, WM_MOUSEHWHEEL, WM_MOUSEMOVE, WM_MOUSEWHEEL,
    WM_QUIT, WM_RBUTTONDOWN, WM_RBUTTONUP, WM_TIMER, WM_XBUTTONDOWN, WM_XBUTTONUP, WNDCLASSW,
};

use crate::inject::{FERRY_TAG, NUDGE_TAG};
use crate::keys::{self, BTN_EXTRA, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT, BTN_SIDE, Scan};
use crate::screen;

/// A whole-edge barrier, ferry's convention: a vertical or horizontal line in virtual-screen
/// pixels; left and top edges on the first pixel, right and bottom one past the last.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Barrier {
    pub id: u32,
    pub x1: i32,
    pub y1: i32,
    pub x2: i32,
    pub y2: i32,
}

/// What the portal would signal.
#[derive(Debug, Clone, PartialEq)]
pub enum Signal {
    Activated {
        activation_id: u32,
        barrier_id: u32,
        x: f64,
        y: f64,
    },
    Deactivated {
        activation_id: u32,
    },
}

/// What EIS would deliver, plus the escape chord.
#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    StartEmulating,
    StopEmulating,
    Motion {
        dx: f32,
        dy: f32,
    },
    /// evdev code; `t_us` on [`crate::monotonic_us`].
    Key {
        code: u16,
        pressed: bool,
        t_us: u64,
    },
    /// evdev `BTN_*`.
    Button {
        code: u16,
        pressed: bool,
    },
    /// 120ths of a notch, positive down / right (the wire's sign).
    Wheel {
        horizontal: bool,
        value120: i32,
    },
    BatchEnd,
    /// The XKB keymap of the active layout.
    Keymap(String),
    /// Win+Ctrl+Esc while captured: the capture already ended here.
    Escape,
}

/// Commands to the hook thread.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// Replaces the barriers. Answered by the return of [`Hook::set_barriers`].
    SetBarriers(Vec<Barrier>),
    Enable,
    Disable,
    /// End the capture `activation_id` (any, for `None`), the cursor to `pos`.
    Release {
        activation_id: Option<u32>,
        pos: Option<(f64, f64)>,
    },
    /// End any capture now, whatever its id: the safety net (`ferry release`, a hung daemon).
    ForceRelease,
    Quit,
}

pub type SignalSink = Box<dyn Fn(Signal) + Send>;
pub type InputSink = Box<dyn Fn(Input) + Send>;

/// Handle to the hook thread. Dropping it stops the thread and lets all input through.
pub struct Hook {
    thread_id: u32,
    queue: Arc<Mutex<VecDeque<Cmd>>>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl std::fmt::Debug for Hook {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hook")
            .field("thread", &self.thread_id)
            .finish()
    }
}

#[derive(Debug, thiserror::Error)]
pub enum HookError {
    #[error("cannot start the hook thread: {0}")]
    Thread(String),
    #[error("cannot install the low-level hooks (error {0})")]
    Install(u32),
}

/// One posted message wakes the thread to read its queue.
const WM_FERRY_CMD: u32 = WM_APP + 1;
/// The desktop check while captured.
const DESKTOP_TIMER: usize = 1;
const DESKTOP_PERIOD_MS: u32 = 250;

impl Hook {
    /// Starts the thread and installs the hooks. `signals` and `input` are called on the hook
    /// thread and must return at once (a low-level hook that takes too long is removed by
    /// Windows).
    pub fn start(signals: SignalSink, input: InputSink) -> Result<Self, HookError> {
        let queue: Arc<Mutex<VecDeque<Cmd>>> = Arc::default();
        let (ready_tx, ready_rx) = std::sync::mpsc::channel::<Result<u32, HookError>>();
        let q = Arc::clone(&queue);
        let join = std::thread::Builder::new()
            .name("ferry-hook".into())
            .spawn(move || run(q, signals, input, ready_tx))
            .map_err(|e| HookError::Thread(e.to_string()))?;
        let thread_id = ready_rx
            .recv()
            .map_err(|_| HookError::Thread("the hook thread ended".into()))??;
        Ok(Self {
            thread_id,
            queue,
            join: Some(join),
        })
    }

    /// Queues `cmd`; the thread runs it on its next wake-up. Never blocks.
    pub fn send(&self, cmd: Cmd) {
        if let Ok(mut q) = self.queue.lock() {
            q.push_back(cmd);
        }
        // SAFETY: posting a message with no pointers to a thread id.
        unsafe {
            PostThreadMessageW(self.thread_id, WM_FERRY_CMD, 0, 0);
        }
    }

    /// The ids of the barriers that are not a horizontal or vertical line: never armed.
    pub fn set_barriers(&self, barriers: Vec<Barrier>) -> Vec<u32> {
        let failed = barriers
            .iter()
            .filter(|b| b.x1 != b.x2 && b.y1 != b.y2)
            .map(|b| b.id)
            .collect();
        self.send(Cmd::SetBarriers(barriers));
        failed
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        self.send(Cmd::Quit);
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

// --- the thread -----------------------------------------------------------------------------

struct Captured {
    activation_id: u32,
    /// Where the cursor is parked.
    pin: (i32, i32),
    /// Where it was when the capture began: the release position if none is given.
    entry: (i32, i32),
    /// Keys and buttons pressed during this capture (reported down, not yet up).
    keys: BTreeSet<u16>,
    buttons: BTreeSet<u16>,
}

struct State {
    queue: Arc<Mutex<VecDeque<Cmd>>>,
    signals: SignalSink,
    input: InputSink,
    hwnd: HWND,
    barriers: Vec<Barrier>,
    enabled: bool,
    captured: Option<Captured>,
    next_activation: u32,
    /// Modifiers as the hook last saw them, for the escape chord.
    win: bool,
    ctrl: bool,
    keymap: String,
    quit: bool,
}

thread_local! {
    static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
}

fn with_state<R>(f: impl FnOnce(&mut State) -> R) -> Option<R> {
    STATE.with(|s| s.try_borrow_mut().ok().and_then(|mut s| s.as_mut().map(f)))
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn run(
    queue: Arc<Mutex<VecDeque<Cmd>>>,
    signals: SignalSink,
    input: InputSink,
    ready: std::sync::mpsc::Sender<Result<u32, HookError>>,
) {
    // SAFETY: Win32 setup on this thread; every handle lives until the thread ends.
    unsafe {
        let hinst = GetModuleHandleW(std::ptr::null());
        let class = wide("FerryHookWindow");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: hinst,
            lpszClassName: class.as_ptr(),
            // SAFETY: all-zero is a valid WNDCLASSW for the fields not set.
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            0,
            class.as_ptr(),
            class.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            std::ptr::null_mut(),
            hinst,
            std::ptr::null(),
        );
        let rid = RAWINPUTDEVICE {
            usUsagePage: 0x01, // generic desktop
            usUsage: 0x02,     // mouse
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        RegisterRawInputDevices(&rid, 1, std::mem::size_of::<RAWINPUTDEVICE>() as u32);

        let keymap = crate::keymap::keymap_text(&crate::keymap::current_names());
        input(Input::Keymap(keymap.clone()));
        STATE.with(|s| {
            *s.borrow_mut() = Some(State {
                queue,
                signals,
                input,
                hwnd,
                barriers: Vec::new(),
                enabled: false,
                captured: None,
                next_activation: 1,
                win: false,
                ctrl: false,
                keymap,
                quit: false,
            });
        });

        let mouse = SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_proc), hinst, 0);
        let kbd = SetWindowsHookExW(WH_KEYBOARD_LL, Some(kbd_proc), hinst, 0);
        if mouse.is_null() || kbd.is_null() {
            let err = windows_sys::Win32::Foundation::GetLastError();
            unhook(mouse);
            unhook(kbd);
            let _ = ready.send(Err(HookError::Install(err)));
            return;
        }
        let _ = ready.send(Ok(GetCurrentThreadId()));
        tracing::info!("capture hooks installed");

        let mut msg: MSG = std::mem::zeroed();
        loop {
            let r = GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0);
            if r <= 0 || msg.message == WM_QUIT {
                break;
            }
            if msg.hwnd.is_null() && msg.message == WM_FERRY_CMD {
                drain_commands();
            } else {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if with_state(|s| s.quit).unwrap_or(true) {
                break;
            }
        }
        with_state(|s| s.release(None, None));
        unhook(mouse);
        unhook(kbd);
        STATE.with(|s| *s.borrow_mut() = None);
    }
}

fn unhook(h: HHOOK) {
    if !h.is_null() {
        // SAFETY: a hook this thread installed.
        unsafe {
            UnhookWindowsHookEx(h);
        }
    }
}

fn drain_commands() {
    loop {
        let cmd = with_state(|s| s.queue.lock().ok().and_then(|mut q| q.pop_front())).flatten();
        let Some(cmd) = cmd else { break };
        with_state(|s| s.command(cmd));
    }
}

impl State {
    fn command(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::SetBarriers(b) => {
                self.barriers = b
                    .into_iter()
                    .filter(|b| b.x1 == b.x2 || b.y1 == b.y2)
                    .collect();
            }
            Cmd::Enable => self.enabled = true,
            Cmd::Disable => {
                self.enabled = false;
                self.release(None, None);
            }
            Cmd::Release { activation_id, pos } => {
                let current = self.captured.as_ref().map(|c| c.activation_id);
                if activation_id.is_none() || activation_id == current {
                    self.release(None, pos);
                }
            }
            Cmd::ForceRelease => self.release(None, None),
            Cmd::Quit => {
                self.release(None, None);
                self.quit = true;
            }
        }
    }

    /// The cursor sits on a barrier's edge and the device pushed through it.
    fn push(&mut self, dx: i32, dy: i32) {
        if !self.enabled || self.captured.is_some() || (dx == 0 && dy == 0) {
            return;
        }
        let Some((cx, cy)) = screen::cursor() else {
            return;
        };
        let hit = self.barriers.iter().find_map(|b| {
            if b.x1 == b.x2 {
                let x = b.x1;
                let (lo, hi) = (b.y1.min(b.y2), b.y1.max(b.y2));
                if !(lo..=hi).contains(&cy) {
                    return None;
                }
                if cx == x - 1 && dx > 0 {
                    Some((b.id, f64::from(x), f64::from(cy)))
                } else if cx == x && dx < 0 {
                    Some((b.id, f64::from(x - 1), f64::from(cy)))
                } else {
                    None
                }
            } else {
                let y = b.y1;
                let (lo, hi) = (b.x1.min(b.x2), b.x1.max(b.x2));
                if !(lo..=hi).contains(&cx) {
                    return None;
                }
                if cy == y - 1 && dy > 0 {
                    Some((b.id, f64::from(cx), f64::from(y)))
                } else if cy == y && dy < 0 {
                    Some((b.id, f64::from(cx), f64::from(y - 1)))
                } else {
                    None
                }
            }
        });
        if let Some((barrier_id, x, y)) = hit {
            self.activate(barrier_id, x, y, (cx, cy));
        }
    }

    fn activate(&mut self, barrier_id: u32, x: f64, y: f64, entry: (i32, i32)) {
        if !crate::session::unlocked() {
            return;
        }
        let activation_id = self.next_activation;
        self.next_activation = self.next_activation.wrapping_add(1).max(1);
        // Park the cursor in the middle of the monitor it left: far from every edge, so no
        // move is ever clipped.
        let mons = screen::monitors();
        let pin = mons
            .iter()
            .find(|m| {
                (m.x..m.x + m.width).contains(&entry.0) && (m.y..m.y + m.height).contains(&entry.1)
            })
            .or_else(|| mons.first())
            .map(|m| (m.x + m.width / 2, m.y + m.height / 2))
            .unwrap_or(entry);
        screen::warp(pin.0, pin.1);
        let names = crate::keymap::current_names();
        let keymap = crate::keymap::keymap_text(&names);
        if keymap != self.keymap {
            self.keymap = keymap.clone();
            (self.input)(Input::Keymap(keymap));
        }
        self.captured = Some(Captured {
            activation_id,
            pin,
            entry,
            keys: BTreeSet::new(),
            buttons: BTreeSet::new(),
        });
        // SAFETY: a timer on this thread's window.
        unsafe {
            SetTimer(self.hwnd, DESKTOP_TIMER, DESKTOP_PERIOD_MS, None);
        }
        tracing::debug!(activation_id, barrier_id, x, y, "activated");
        (self.signals)(Signal::Activated {
            activation_id,
            barrier_id,
            x,
            y,
        });
        (self.input)(Input::StartEmulating);
    }

    /// Ends the capture, if any: input flows locally again, the cursor goes to `pos` (or back
    /// where it crossed), and the device side is told. `escape`: the capture ended here.
    fn release(&mut self, escape: Option<()>, pos: Option<(f64, f64)>) {
        let Some(c) = self.captured.take() else {
            return;
        };
        // SAFETY: the timer set in `activate`.
        unsafe {
            KillTimer(self.hwnd, DESKTOP_TIMER);
        }
        let (x, y) = pos
            .filter(|(x, y)| x.is_finite() && y.is_finite())
            .map(|(x, y)| (x.round() as i32, y.round() as i32))
            .unwrap_or(c.entry);
        screen::warp(x, y);
        // What is still down on the other side goes up there with the Leave; locally nothing
        // was pressed.
        (self.input)(Input::StopEmulating);
        if escape.is_some() {
            (self.input)(Input::Escape);
        }
        (self.signals)(Signal::Deactivated {
            activation_id: c.activation_id,
        });
    }

    fn now() -> u64 {
        crate::monotonic_us()
    }

    /// A key from the hook. True: swallow it.
    fn key(&mut self, k: &KBDLLHOOKSTRUCT) -> bool {
        let pressed = k.flags & LLKHF_UP == 0;
        match k.vkCode as u16 {
            VK_LWIN | VK_RWIN => self.win = pressed,
            vk if vk == VK_CONTROL || vk == 0xA2 || vk == 0xA3 => self.ctrl = pressed,
            _ => {}
        }
        let Some(cap) = self.captured.as_mut() else {
            return false;
        };
        if pressed && k.vkCode as u16 == VK_ESCAPE && self.win && self.ctrl {
            self.release(Some(()), None);
            return true;
        }
        // The fake left Ctrl Windows sends before AltGr, and the fake shifts around E0 keys.
        if k.scanCode & 0x200 != 0 {
            return true;
        }
        let code = match k.vkCode as u16 {
            VK_PAUSE => Some(keys::KEY_PAUSE),
            VK_NUMLOCK => Some(keys::KEY_NUMLOCK),
            _ => keys::to_evdev(Scan {
                code: k.scanCode as u16,
                extended: k.flags & LLKHF_EXTENDED != 0,
            }),
        };
        let Some(code) = code else {
            return true;
        };
        if pressed {
            // Windows repeats a held key; EIS does not, and the target repeats on its own.
            if !cap.keys.insert(code) {
                return true;
            }
        } else if !cap.keys.remove(&code) {
            // Pressed before the capture began: the release belongs to this machine.
            return false;
        }
        let t_us = Self::now();
        (self.input)(Input::Key {
            code,
            pressed,
            t_us,
        });
        (self.input)(Input::BatchEnd);
        true
    }

    /// A mouse event from the hook. True: swallow it.
    fn mouse(&mut self, msg: u32, m: &MSLLHOOKSTRUCT) -> bool {
        let Some(cap) = self.captured.as_mut() else {
            return false;
        };
        let hi = ((m.mouseData >> 16) & 0xFFFF) as u16;
        let out = match msg {
            WM_MOUSEMOVE => {
                let dx = m.pt.x - cap.pin.0;
                let dy = m.pt.y - cap.pin.1;
                if dx == 0 && dy == 0 {
                    return true;
                }
                Input::Motion {
                    dx: dx as f32,
                    dy: dy as f32,
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONUP | WM_RBUTTONDOWN | WM_RBUTTONUP | WM_MBUTTONDOWN
            | WM_MBUTTONUP | WM_XBUTTONDOWN | WM_XBUTTONUP => {
                let (code, pressed) = match msg {
                    WM_LBUTTONDOWN => (BTN_LEFT, true),
                    WM_LBUTTONUP => (BTN_LEFT, false),
                    WM_RBUTTONDOWN => (BTN_RIGHT, true),
                    WM_RBUTTONUP => (BTN_RIGHT, false),
                    WM_MBUTTONDOWN => (BTN_MIDDLE, true),
                    WM_MBUTTONUP => (BTN_MIDDLE, false),
                    WM_XBUTTONDOWN => (if hi == 2 { BTN_EXTRA } else { BTN_SIDE }, true),
                    _ => (if hi == 2 { BTN_EXTRA } else { BTN_SIDE }, false),
                };
                if pressed {
                    cap.buttons.insert(code);
                } else if !cap.buttons.remove(&code) {
                    return false;
                }
                Input::Button { code, pressed }
            }
            WM_MOUSEWHEEL => Input::Wheel {
                horizontal: false,
                value120: -i32::from(hi as i16),
            },
            WM_MOUSEHWHEEL => Input::Wheel {
                horizontal: true,
                value120: i32::from(hi as i16),
            },
            _ => return true,
        };
        (self.input)(out);
        (self.input)(Input::BatchEnd);
        true
    }
}

unsafe extern "system" fn kbd_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: for WH_KEYBOARD_LL, lparam points to a KBDLLHOOKSTRUCT for this call.
        let k = unsafe { &*(lparam as *const KBDLLHOOKSTRUCT) };
        if k.dwExtraInfo != FERRY_TAG && with_state(|s| s.key(k)).unwrap_or(false) {
            return 1;
        }
    }
    // SAFETY: passing the call on, as every hook must.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn mouse_proc(code: i32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    if code >= 0 {
        // SAFETY: for WH_MOUSE_LL, lparam points to an MSLLHOOKSTRUCT for this call.
        let m = unsafe { &*(lparam as *const MSLLHOOKSTRUCT) };
        if m.dwExtraInfo != FERRY_TAG && with_state(|s| s.mouse(wparam as u32, m)).unwrap_or(false)
        {
            return 1;
        }
    }
    // SAFETY: as above.
    unsafe { CallNextHookEx(std::ptr::null_mut(), code, wparam, lparam) }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    match msg {
        WM_INPUT => {
            if let Some((dx, dy)) = raw_mouse_delta(lparam) {
                with_state(|s| s.push(dx, dy));
            }
            // WM_INPUT must reach DefWindowProc so the system frees the input.
        }
        WM_TIMER if wparam == DESKTOP_TIMER => {
            with_state(|s| {
                if s.captured.is_some() && !crate::session::unlocked() {
                    tracing::info!("the input desktop changed (locked, UAC): capture ends");
                    s.release(Some(()), None);
                }
            });
            return 0;
        }
        _ => {}
    }
    // SAFETY: default handling.
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

/// The relative motion of one raw mouse report, or `None` for an absolute device, a report
/// ferry injected, or no motion.
fn raw_mouse_delta(lparam: LPARAM) -> Option<(i32, i32)> {
    // SAFETY: GetRawInputData into a RAWINPUT-sized, aligned buffer; size checked.
    unsafe {
        let mut raw: RAWINPUT = std::mem::zeroed();
        let mut size = std::mem::size_of::<RAWINPUT>() as u32;
        let n = GetRawInputData(
            lparam as HRAWINPUT,
            RID_INPUT,
            (&mut raw as *mut RAWINPUT).cast(),
            &mut size,
            std::mem::size_of::<RAWINPUTHEADER>() as u32,
        );
        if n == u32::MAX || raw.header.dwType != RIM_TYPEMOUSE {
            return None;
        }
        let m = raw.data.mouse;
        if u32::from(m.usFlags) & u32::from(MOUSE_MOVE_ABSOLUTE) != 0 {
            return None;
        }
        // Injected input has no device; only ferry's own nudge counts among it.
        if raw.header.hDevice.is_null() && m.ulExtraInformation as usize != NUDGE_TAG {
            return None;
        }
        if m.ulExtraInformation as usize == FERRY_TAG {
            return None;
        }
        (m.lLastX != 0 || m.lLastY != 0).then_some((m.lLastX, m.lLastY))
    }
}

/// For a caller that wants to wait: how long a release may take to show (one message round).
pub const RELEASE_LATENCY: Duration = Duration::from_millis(5);

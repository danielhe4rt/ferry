//! The Windows input thread: the same [`InputCmd`] surface as the Wayland one, carried out
//! with `SendInput` (ferry-win).
//!
//! - **Keys** are scancodes, so the keymap the source sends is not needed: Windows types them
//!   through its own layout. `SetKeymap` is only counted.
//! - **Absolute motion** is in Windows virtual-screen pixels: the Windows peer reports its
//!   monitors in pixels with scale 1, so "global logical" and the virtual screen are one space.
//! - **Scroll**: a wheel step is 120ths of a notch, as on the wire; a finger or continuous
//!   scroll in logical pixels becomes 120ths at 15 px a notch, Hyprland's wheel step.
//!
//! `SendInput` does not block, so there is no ring: every command is issued as it arrives.

use std::sync::Arc;
use std::sync::mpsc;
use std::time::Duration;

use calloop::EventLoop;
use calloop::channel::{self, Event, SyncSender};

use crate::held::HeldSet;
use crate::{
    Axis, AxisSource, CHANNEL_CAPACITY, Error, EventSink, InputCmd, InputConfig, InputEvent,
    MODIFIER_KEYCODES, Result, Shared,
};

/// Logical pixels per wheel notch (Hyprland's step), for finger and continuous scroll.
const PX_PER_NOTCH: f64 = 15.0;

struct State {
    sink: EventSink,
    shared: Arc<Shared>,
    held: HeldSet,
    /// Fractions of a 120th left over from finger/continuous scroll, per axis.
    rest: [f64; 2],
    quit: bool,
    /// Logged once: SendInput refused (the secure desktop is up).
    refused: bool,
}

impl State {
    fn emit(&mut self, e: InputEvent) {
        (self.sink)(e);
    }

    fn check(&mut self, r: std::result::Result<(), ferry_win::inject::InjectError>) {
        match r {
            Ok(()) => self.refused = false,
            Err(ferry_win::inject::InjectError::Unmapped(code)) => {
                tracing::debug!(code, "no Windows scancode for this key; dropped");
            }
            Err(e) => {
                if !self.refused {
                    tracing::warn!(error = %e, "injection refused");
                    self.refused = true;
                }
            }
        }
    }

    fn key(&mut self, code: u32, pressed: bool) {
        // A repeated press or a release of a key never pressed is not forwarded twice.
        if !self.held.key(code, pressed) {
            return;
        }
        let Ok(code16) = u16::try_from(code) else {
            return;
        };
        let r = ferry_win::inject::key(code16, pressed);
        self.check(r);
    }

    fn button(&mut self, button: u32, pressed: bool) {
        if !self.held.button(button, pressed) {
            return;
        }
        let Ok(b) = u16::try_from(button) else {
            return;
        };
        let r = ferry_win::inject::button(b, pressed);
        self.check(r);
    }

    fn release_all(&mut self) {
        let keys: Vec<u32> = self.held.keys().collect();
        let buttons: Vec<u32> = self.held.buttons().collect();
        for k in keys {
            self.key(k, false);
        }
        for b in buttons {
            self.button(b, false);
        }
    }

    fn axis(&mut self, axis: Axis, source: AxisSource, value: f64, value120: Option<i32>) {
        let i = usize::from(axis == Axis::Horizontal);
        let steps = match (source, value120) {
            (AxisSource::Wheel, Some(v)) => v,
            _ => {
                if !value.is_finite() {
                    Shared::bump(&self.shared.counters.nonfinite_dropped);
                    return;
                }
                let exact = value * 120.0 / PX_PER_NOTCH + self.rest[i];
                let whole = exact.trunc();
                self.rest[i] = exact - whole;
                whole as i32
            }
        };
        let r = ferry_win::inject::scroll(axis == Axis::Horizontal, steps);
        self.check(r);
    }

    fn handle(&mut self, cmd: InputCmd) {
        match cmd {
            InputCmd::Key { code, pressed } => self.key(code, pressed),
            InputCmd::Button { button, pressed } => self.button(button, pressed),
            InputCmd::Motion { x, y } => {
                if !(x.is_finite() && y.is_finite()) {
                    Shared::bump(&self.shared.counters.nonfinite_dropped);
                    return;
                }
                let r = ferry_win::inject::motion_abs(x, y);
                self.check(r);
            }
            InputCmd::MotionRel { dx, dy } => {
                if let Some((x, y)) = ferry_win::screen::cursor() {
                    let r = ferry_win::inject::motion_abs(f64::from(x) + dx, f64::from(y) + dy);
                    self.check(r);
                }
            }
            InputCmd::Axis {
                axis,
                source,
                value,
                value120,
            } => self.axis(axis, source, value, value120),
            InputCmd::AxisStop { axis, .. } => {
                self.rest[usize::from(axis == Axis::Horizontal)] = 0.0;
            }
            InputCmd::SetKeymap(_) => {
                // Nothing to load, and the held keys stay down: scancodes mean the same.
                Shared::bump(&self.shared.counters.keyboards);
            }
            InputCmd::SetLayout(_) => Shared::bump(&self.shared.counters.layout_updates),
            InputCmd::ReleaseAll => {
                self.release_all();
                self.emit(InputEvent::Reset);
            }
            InputCmd::Sync(reply) => {
                let _ = reply.send(());
            }
            InputCmd::Stop => {
                self.release_all();
                self.quit = true;
            }
        }
    }
}

pub fn spawn(
    _cfg: InputConfig,
    sink: EventSink,
    ready_tx: mpsc::Sender<Result<()>>,
    shared: Arc<Shared>,
) -> Result<(SyncSender<InputCmd>, std::thread::JoinHandle<()>)> {
    let (tx, rx) = channel::sync_channel::<InputCmd>(CHANNEL_CAPACITY);
    let join = std::thread::Builder::new()
        .name("ferry-inject".into())
        .spawn(move || {
            if let Err(e) = run(sink, rx, &ready_tx, shared) {
                let _ = ready_tx.send(Err(e));
            }
        })?;
    Ok((tx, join))
}

fn run(
    sink: EventSink,
    rx: channel::Channel<InputCmd>,
    ready_tx: &mpsc::Sender<Result<()>>,
    shared: Arc<Shared>,
) -> Result<()> {
    let mut lp: EventLoop<'static, State> =
        EventLoop::try_new().map_err(|e| Error::Input(e.to_string()))?;
    lp.handle()
        .insert_source(rx, |ev, _, st: &mut State| match ev {
            Event::Msg(cmd) => st.handle(cmd),
            Event::Closed => st.quit = true,
        })
        .map_err(|e| Error::Input(e.to_string()))?;
    let mut st = State {
        sink,
        shared,
        held: HeldSet::default(),
        rest: [0.0; 2],
        quit: false,
        refused: false,
    };
    // The start-up reset: every modifier up, whatever the last session left down.
    for code in MODIFIER_KEYCODES {
        if let Ok(c) = u16::try_from(code) {
            let _ = ferry_win::inject::key(c, false);
        }
    }
    tracing::info!("input ready (SendInput)");
    st.emit(InputEvent::Ready);
    let _ = ready_tx.send(Ok(()));
    while !st.quit {
        lp.dispatch(Some(Duration::from_secs(1)), &mut st)
            .map_err(|e| Error::Input(e.to_string()))?;
        if st
            .shared
            .overflow
            .swap(false, std::sync::atomic::Ordering::Relaxed)
        {
            Shared::bump(&st.shared.counters.overflows);
            st.release_all();
            st.emit(InputEvent::Overflow { queued: 0 });
        }
    }
    Ok(())
}

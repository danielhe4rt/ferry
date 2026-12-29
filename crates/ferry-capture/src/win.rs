//! ferry-capture on Windows: the same [`Portal`] / [`EisSource`] surface ferryd drives on
//! Hyprland, carried by ferry-win's hook thread.
//!
//! - [`Portal::open`] starts the hook thread. It hands back the portal side (barriers,
//!   enable, release; activation signals) and an [`EisHandle`]: the stream of captured input
//!   that the `capture` thread turns into `SourceEvent`s, as it would an EIS socket.
//! - The lock check reads the input desktop ([`lock_check_local`]): anything but the user's
//!   own desktop counts as locked.

use std::io;
use std::sync::Arc;
use std::time::Duration;

use calloop::channel::{self, Channel};
use calloop::{EventSource, Poll, PostAction, Readiness, Token, TokenFactory};
use ferry_core::geom::Point;
use ferry_core::source::{LockCheck, PortalCmd, ScrollIn, SourceEvent};
use ferry_win::hook::{self, Hook};
use tokio::sync::mpsc;

/// What a Windows portal call can fail with.
#[derive(Debug, thiserror::Error)]
pub enum PortalError {
    #[error("capture hooks: {0}")]
    Hook(#[from] hook::HookError),
    #[error("the hook thread is gone")]
    Gone,
}

/// A monitor of this machine as the portal would list it: local logical (Windows pixels).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Zone {
    pub x: i32,
    pub y: i32,
    pub w: u32,
    pub h: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lost {
    OwnerChanged { name: String },
    SessionClosed,
    BusClosed,
}

#[derive(Debug, Clone, PartialEq)]
pub enum PortalSignal {
    Activated {
        activation_id: u32,
        barrier_id: u32,
        x: f64,
        y: f64,
    },
    Deactivated {
        activation_id: u32,
    },
    Disabled,
    ZonesChanged,
    Lost(Lost),
}

impl PortalSignal {
    pub fn into_source_event(self, lock: LockCheck) -> Result<SourceEvent, Lost> {
        Ok(match self {
            PortalSignal::Activated {
                activation_id,
                barrier_id,
                x,
                y,
            } => SourceEvent::Activated {
                activation_id,
                barrier_id,
                x,
                y,
                lock,
            },
            PortalSignal::Deactivated { activation_id } => {
                SourceEvent::Deactivated { activation_id }
            }
            PortalSignal::Disabled => SourceEvent::Disabled,
            PortalSignal::ZonesChanged => SourceEvent::ZonesChanged,
            PortalSignal::Lost(lost) => return Err(lost),
        })
    }

    /// The per-activation lock check, from the input desktop.
    pub async fn checked_local(self) -> Result<SourceEvent, Lost> {
        let lock = match self {
            PortalSignal::Activated { .. } => lock_check_local(),
            _ => LockCheck::Unknown,
        };
        self.into_source_event(lock)
    }
}

/// The Windows lock check: the user's own desktop has the input, or not.
pub fn lock_check_local() -> LockCheck {
    if ferry_win::session::unlocked() {
        LockCheck::Unlocked
    } else {
        LockCheck::Locked
    }
}

/// How the captured input reaches the `capture` thread: the Windows stand-in for the EIS fd.
pub type EisHandle = Channel<EisOutput>;

#[derive(Debug, Clone, PartialEq)]
pub enum EisOutput {
    Event(SourceEvent),
    KeyboardLost,
    Ended(EisEnd),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EisEnd {
    Eof,
    Disconnected {
        reason: String,
        explanation: Option<String>,
    },
    Error(String),
}

/// The portal side of a capture session.
pub struct Portal {
    hook: Arc<Hook>,
    signals: mpsc::UnboundedReceiver<PortalSignal>,
    path: String,
}

impl std::fmt::Debug for Portal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Portal")
            .field("session", &self.path)
            .finish()
    }
}

/// Wheel notch in logical px, as on Hyprland (EIS's `value = value120 * 15 / 120`).
const PX_PER_NOTCH: f32 = 15.0;

fn translate(i: hook::Input) -> Option<EisOutput> {
    Some(EisOutput::Event(match i {
        hook::Input::StartEmulating => SourceEvent::StartEmulating,
        hook::Input::StopEmulating => SourceEvent::StopEmulating,
        hook::Input::Motion { dx, dy } => SourceEvent::Motion { dx, dy },
        hook::Input::Key {
            code,
            pressed,
            t_us,
        } => SourceEvent::Key {
            code,
            pressed,
            t_eis: ferry_core::Micros(t_us),
        },
        hook::Input::Button { code, pressed } => SourceEvent::Button { code, pressed },
        hook::Input::Wheel {
            horizontal,
            value120,
        } => SourceEvent::Scroll(ScrollIn {
            axis: u8::from(horizontal),
            source: 0,
            value: value120 as f32 * PX_PER_NOTCH / 120.0,
            value120: Some(value120),
            stop: false,
        }),
        hook::Input::BatchEnd => SourceEvent::BatchEnd,
        hook::Input::Keymap(text) => SourceEvent::Keymap { text },
        hook::Input::Escape => SourceEvent::ForceRelease,
    }))
}

impl Portal {
    /// Starts the hooks. Capture stays off until [`PortalCmd::Enable`].
    pub async fn open() -> Result<(Self, EisHandle), PortalError> {
        let (sig_tx, signals) = mpsc::unbounded_channel();
        let (eis_tx, eis_rx) = channel::channel::<EisOutput>();
        let hook = Hook::start(
            Box::new(move |s| {
                let _ = sig_tx.send(match s {
                    hook::Signal::Activated {
                        activation_id,
                        barrier_id,
                        x,
                        y,
                    } => PortalSignal::Activated {
                        activation_id,
                        barrier_id,
                        x,
                        y,
                    },
                    hook::Signal::Deactivated { activation_id } => {
                        PortalSignal::Deactivated { activation_id }
                    }
                });
            }),
            Box::new(move |i| {
                if let Some(out) = translate(i) {
                    let _ = eis_tx.send(out);
                }
            }),
        )?;
        Ok((
            Self {
                hook: Arc::new(hook),
                signals,
                path: "windows-hook".into(),
            },
            eis_rx,
        ))
    }

    pub fn session_path(&self) -> &str {
        &self.path
    }

    /// The handle the safety net uses: it ends any capture from any thread.
    pub fn releaser(&self) -> Releaser {
        Releaser(Arc::clone(&self.hook))
    }

    /// Cancel-safe.
    pub async fn next_signal(&mut self) -> PortalSignal {
        match self.signals.recv().await {
            Some(s) => s,
            None => PortalSignal::Lost(Lost::SessionClosed),
        }
    }

    pub async fn execute(&mut self, cmd: &PortalCmd) -> Result<Option<SourceEvent>, PortalError> {
        match cmd {
            PortalCmd::SetBarriers { barriers, .. } => {
                let list = barriers
                    .iter()
                    .map(|b| hook::Barrier {
                        id: b.id,
                        x1: b.pos.0,
                        y1: b.pos.1,
                        x2: b.pos.2,
                        y2: b.pos.3,
                    })
                    .collect();
                let failed = self.hook.set_barriers(list);
                tracing::debug!(n = barriers.len(), ?failed, "SetPointerBarriers (hooks)");
                return Ok(Some(SourceEvent::BarriersSet { failed }));
            }
            PortalCmd::Enable => self.hook.send(hook::Cmd::Enable),
            PortalCmd::Disable => self.hook.send(hook::Cmd::Disable),
            PortalCmd::Release { activation_id, pos } => self.hook.send(hook::Cmd::Release {
                activation_id: *activation_id,
                pos: pos.map(|p: Point| (p.x, p.y)),
            }),
        }
        Ok(None)
    }

    pub async fn close(self) {
        self.hook.send(hook::Cmd::Disable);
    }
}

/// Ends any capture now, from any thread (`ferry release`, a hung driver, the panic hook).
#[derive(Clone)]
pub struct Releaser(Arc<Hook>);

impl Releaser {
    pub fn release(&self) {
        self.0.send(hook::Cmd::ForceRelease);
    }
}

static RELEASER: std::sync::Mutex<Option<Releaser>> = std::sync::Mutex::new(None);

/// The session the safety net ends: set when a portal opens.
pub fn set_releaser(r: Option<Releaser>) {
    if let Ok(mut g) = RELEASER.lock() {
        *g = r;
    }
}

/// Ends any capture of the current session, from any thread. False: no session.
pub fn release_any() -> bool {
    match RELEASER.lock().ok().and_then(|g| g.clone()) {
        Some(r) => {
            r.release();
            true
        }
        None => false,
    }
}

/// The captured input as a calloop source, as the EIS socket is on Linux.
pub struct EisSource {
    rx: Channel<EisOutput>,
}

impl std::fmt::Debug for EisSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("EisSource(windows hook)")
    }
}

impl EisSource {
    pub fn new(handle: EisHandle) -> io::Result<Self> {
        Ok(Self { rx: handle })
    }
}

impl EventSource for EisSource {
    type Event = EisOutput;
    type Metadata = ();
    type Ret = ();
    type Error = io::Error;

    fn process_events<F>(
        &mut self,
        readiness: Readiness,
        token: Token,
        mut callback: F,
    ) -> Result<PostAction, Self::Error>
    where
        F: FnMut(Self::Event, &mut Self::Metadata) -> Self::Ret,
    {
        let mut ended = false;
        let r = self.rx.process_events(readiness, token, |ev, _| match ev {
            channel::Event::Msg(out) => callback(out, &mut ()),
            channel::Event::Closed => ended = true,
        });
        let r = r.map_err(|e| io::Error::other(e.to_string()))?;
        if ended {
            callback(EisOutput::Ended(EisEnd::Eof), &mut ());
            return Ok(PostAction::Remove);
        }
        Ok(r)
    }

    fn register(&mut self, poll: &mut Poll, f: &mut TokenFactory) -> calloop::Result<()> {
        self.rx.register(poll, f)
    }

    fn reregister(&mut self, poll: &mut Poll, f: &mut TokenFactory) -> calloop::Result<()> {
        self.rx.reregister(poll, f)
    }

    fn unregister(&mut self, poll: &mut Poll) -> calloop::Result<()> {
        self.rx.unregister(poll)
    }
}

/// No logind on Windows: suspend is seen as the desktop going away, or the peer going silent.
pub struct Logind;

impl Logind {
    pub async fn connect() -> Result<Self, io::Error> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "no logind on Windows",
        ))
    }

    pub async fn next(&mut self) -> Option<SourceEvent> {
        std::future::pending().await
    }
}

/// Unused on Windows; kept so callers spell one timeout.
pub const LOCK_CHECK_TIMEOUT: Duration = Duration::from_millis(50);

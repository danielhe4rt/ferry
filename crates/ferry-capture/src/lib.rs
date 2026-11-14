//! ferry's capture side, portal backend.
//!
//! What runs where in ferryd:
//!
//! | Thread | Uses |
//! |---|---|
//! | `ctl` (tokio) | `release_input_capture` at start, then [`Portal`]: open, [`Portal::execute`] for every [`ferry_core::source::PortalCmd`], [`Portal::next_signal`] → `PortalSignal::checked` (the per-activation lock check) → `SourceEvent`; `lock_check_async` for `CheckLock`; [`Logind`] for `PrepareForSleep` |
//! | `capture` (calloop) | [`EisSource`] on the [`EisHandle`] from [`Portal::open`]: EIS → `SourceEvent`, and [`EisOutput::Ended`] when the stream ends |
//!
//! On Windows ([`win`]) the same surface runs on ferry-win's low-level hooks.

#![forbid(unsafe_code)]

#[cfg(unix)]
pub mod eis;
#[cfg(unix)]
pub mod hypr;
#[cfg(unix)]
pub mod logind;
#[cfg(unix)]
pub mod portal;
#[cfg(windows)]
pub mod win;

#[cfg(unix)]
pub use eis::{EisEnd, EisOutput, EisSource};
#[cfg(unix)]
pub use hypr::{
    LOCK_CHECK_TIMEOUT, lock_check, lock_check_async, lock_from_answer, release_input_capture,
};
#[cfg(unix)]
pub use logind::Logind;
#[cfg(unix)]
pub use portal::{Lost, Portal, PortalError, PortalSignal, Zone, edge_barrier, inside_point};

/// What the capture thread reads captured input from: the EIS socket.
#[cfg(unix)]
pub type EisHandle = std::os::fd::OwnedFd;

#[cfg(windows)]
pub use win::{
    EisEnd, EisHandle, EisOutput, EisSource, LOCK_CHECK_TIMEOUT, Logind, Lost, Portal,
    PortalError, PortalSignal, Releaser, Zone, lock_check_local,
};

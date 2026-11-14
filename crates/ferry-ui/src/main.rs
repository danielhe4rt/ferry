//! `ferry-ui`: Ferry's Windows UI. The Linux UI is an Omarchy shell (Quickshell) plugin, which
//! cannot run on Windows; this is the same panel as a web page in WebView2, plus a tray icon in
//! place of the bar widget.
//!
//! | Piece | Where |
//! |---|---|
//! | the tray icon and its menu | here (tray-icon) |
//! | the panel window | here (tao + wry, WebView2) |
//! | the page: Screens, Pair, Settings | `web/`, reusing the plugin's `Model.js`, `Geometry.js`, `Arrange.js`, `Strings.js` from `plugin/` unchanged |
//! | the connection to ferryd | here: the named pipe, JSON lines passed through to the page as they are |
//!
//! The page holds every rule; this host only carries lines. See `web/` for the bridge
//! (`window.ferryBridge`, `window.ipc.postMessage`).

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(not(windows))]
#[expect(clippy::print_stderr, reason = "the only output of a stub binary")]
fn main() {
    eprintln!("ferry-ui is the Windows UI; on Linux the UI is the Omarchy shell plugin");
}

#[cfg(windows)]
mod app;

#[cfg(windows)]
fn main() {
    app::run();
}

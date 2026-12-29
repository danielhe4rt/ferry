//! The Windows host: tray icon, panel window, and the pipe to ferryd.

use std::borrow::Cow;
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Window, WindowBuilder};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::windows::named_pipe::ClientOptions;
use tokio::sync::mpsc;
use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use wry::http::{Request, Response, header::CONTENT_TYPE};
use wry::{PageLoadEvent, WebView, WebViewBuilder};

/// What reaches the event loop from other threads.
#[derive(Debug)]
enum UserEvent {
    /// One line from ferryd, as it came.
    Line(String),
    Connected(bool),
    /// A message the page posted (`window.ipc.postMessage`).
    Page(String),
    PageLoaded,
    Tray(TrayIconEvent),
    Menu(MenuEvent),
}

/// What the pipe task is asked to do.
enum Out {
    Line(String),
    /// Drop the connection and connect again: the page (re)loaded and needs a fresh `hello`.
    Reconnect,
}

/// ferryd's pipe, the rule of `ferryd::paths::pipe_name` and the CLI.
fn pipe_name() -> String {
    let user = std::env::var("USERNAME").unwrap_or_else(|_| "user".into());
    format!(r"\\.\pipe\ferryd-{user}")
}

/// Ids at or above this are the host's own requests (tray menu); the page's are below.
const HOST_ID_BASE: u64 = 1 << 40;

pub fn run() {
    init_logging();
    let Some(_instance) = ferry_win::session::SingleInstance::acquire(r"Local\ferry-ui") else {
        tracing::info!("ferry-ui already runs");
        return;
    };
    let show_at_start = !std::env::args().any(|a| a == "--tray");

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    // --- the pipe ---------------------------------------------------------------------------
    let (out_tx, out_rx) = mpsc::unbounded_channel::<Out>();
    {
        let proxy = proxy.clone();
        std::thread::Builder::new()
            .name("ferry-pipe".into())
            .spawn(move || pipe_thread(proxy, out_rx))
            .expect("a thread starts");
    }

    // --- the window and the page ------------------------------------------------------------
    let window = WindowBuilder::new()
        .with_title("Ferry")
        .with_inner_size(LogicalSize::new(1040.0, 680.0))
        .with_min_inner_size(LogicalSize::new(720.0, 480.0))
        .with_visible(false)
        .build(&event_loop)
        .expect("a window opens");

    let (web_dir, plugin_dir) = asset_dirs();
    tracing::info!(web = %web_dir.display(), plugin = %plugin_dir.display(), "assets");
    let webview = {
        let p_ipc = proxy.clone();
        let p_load = proxy.clone();
        WebViewBuilder::new()
            .with_custom_protocol("ferry".into(), move |_id, req| {
                serve(&web_dir, &plugin_dir, &req)
            })
            .with_url("ferry://app/index.html")
            .with_ipc_handler(move |req: Request<String>| {
                let _ = p_ipc.send_event(UserEvent::Page(req.into_body()));
            })
            .with_on_page_load_handler(move |ev, _url| {
                if matches!(ev, PageLoadEvent::Finished) {
                    let _ = p_load.send_event(UserEvent::PageLoaded);
                }
            })
            .with_devtools(cfg!(debug_assertions))
            .build(&window)
            .expect("WebView2 starts (is the WebView2 runtime installed?)")
    };

    // --- the tray ---------------------------------------------------------------------------
    let menu = Menu::new();
    let open = MenuItem::new("Open Ferry", true, None);
    let screens = MenuItem::new("Screens", true, None);
    let pair = MenuItem::new("Pair a machine", true, None);
    let settings = MenuItem::new("Settings", true, None);
    let lock = CheckMenuItem::new("Lock to this machine", true, false, None);
    let release = MenuItem::new("Bring input home", true, None);
    let quit = MenuItem::new("Quit Ferry UI", true, None);
    let _ = menu.append_items(&[
        &open,
        &PredefinedMenuItem::separator(),
        &screens,
        &pair,
        &settings,
        &PredefinedMenuItem::separator(),
        &lock,
        &release,
        &PredefinedMenuItem::separator(),
        &quit,
    ]);
    let tray: TrayIcon = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Ferry")
        .with_icon(state_icon("off"))
        .build()
        .expect("a tray icon");
    {
        let p = proxy.clone();
        TrayIconEvent::set_event_handler(Some(move |e| {
            let _ = p.send_event(UserEvent::Tray(e));
        }));
        let p = proxy.clone();
        MenuEvent::set_event_handler(Some(move |e| {
            let _ = p.send_event(UserEvent::Menu(e));
        }));
    }

    let mut host = Host {
        window,
        webview,
        tray,
        lock,
        out: out_tx,
        next_id: HOST_ID_BASE,
        loaded: false,
        pending_view: show_at_start.then(|| "arrange".to_string()),
        state: String::new(),
    };
    let ids = MenuIds {
        open: open.id().clone(),
        screens: screens.id().clone(),
        pair: pair.id().clone(),
        settings: settings.id().clone(),
        lock: host.lock.id().clone(),
        release: release.id().clone(),
        quit: quit.id().clone(),
    };

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => host.window.set_visible(false),
            Event::UserEvent(ev) => {
                if host.on_event(ev, &ids) {
                    *control_flow = ControlFlow::Exit;
                }
            }
            _ => {}
        }
    });
}

struct MenuIds {
    open: tray_icon::menu::MenuId,
    screens: tray_icon::menu::MenuId,
    pair: tray_icon::menu::MenuId,
    settings: tray_icon::menu::MenuId,
    lock: tray_icon::menu::MenuId,
    release: tray_icon::menu::MenuId,
    quit: tray_icon::menu::MenuId,
}

struct Host {
    window: Window,
    webview: WebView,
    tray: TrayIcon,
    lock: CheckMenuItem,
    out: mpsc::UnboundedSender<Out>,
    next_id: u64,
    loaded: bool,
    /// A view to show once the page has loaded.
    pending_view: Option<String>,
    state: String,
}

impl Host {
    /// True: quit.
    fn on_event(&mut self, ev: UserEvent, ids: &MenuIds) -> bool {
        match ev {
            UserEvent::Line(line) => {
                let arg = serde_json::to_string(&line).unwrap_or_else(|_| "\"\"".into());
                self.js(&format!(
                    "window.ferryBridge && window.ferryBridge.onLine({arg})"
                ));
            }
            UserEvent::Connected(up) => {
                self.js(&format!(
                    "window.ferryBridge && window.ferryBridge.onConnected({up})"
                ));
                if !up {
                    self.set_state("off", "Ferry: ferryd is not running");
                }
            }
            UserEvent::PageLoaded => {
                self.loaded = true;
                // A fresh page needs a fresh hello and snapshots.
                let _ = self.out.send(Out::Reconnect);
                if let Some(view) = self.pending_view.take() {
                    self.show(&view);
                }
            }
            UserEvent::Page(msg) => return self.on_page(&msg),
            UserEvent::Tray(TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            }) => {
                if self.window.is_visible() {
                    self.window.set_visible(false);
                } else {
                    self.show("");
                }
            }
            UserEvent::Tray(TrayIconEvent::DoubleClick { .. }) => self.show(""),
            UserEvent::Tray(_) => {}
            UserEvent::Menu(m) => {
                let id = &m.id;
                if *id == ids.open {
                    self.show("");
                } else if *id == ids.screens {
                    self.show("arrange");
                } else if *id == ids.pair {
                    self.show("pair");
                } else if *id == ids.settings {
                    self.show("settings");
                } else if *id == ids.lock {
                    let on = self.lock.is_checked();
                    self.request("lock", serde_json::json!({ "on": on }));
                } else if *id == ids.release {
                    self.request("release", serde_json::Value::Null);
                } else if *id == ids.quit {
                    return true;
                }
            }
        }
        false
    }

    fn on_page(&mut self, msg: &str) -> bool {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(msg) else {
            tracing::debug!("a page message that is not JSON");
            return false;
        };
        match v.get("kind").and_then(|k| k.as_str()) {
            Some("line") => {
                if let Some(line) = v.get("line").and_then(|l| l.as_str()) {
                    let _ = self.out.send(Out::Line(line.to_owned()));
                }
            }
            Some("hide") => self.window.set_visible(false),
            // A `ui` event from ferryd (a toast's Open): bring the window forward on that view.
            Some("show") => {
                let view = v
                    .get("view")
                    .and_then(|s| s.as_str())
                    .unwrap_or("")
                    .to_owned();
                self.show(&view);
            }
            Some("copy") => {
                if let Some(t) = v.get("text").and_then(|t| t.as_str()) {
                    ferry_win::clipboard::set_text(t);
                }
            }
            Some("tray") => {
                let state = v.get("state").and_then(|s| s.as_str()).unwrap_or("off");
                let tip = v.get("tooltip").and_then(|s| s.as_str()).unwrap_or("Ferry");
                self.set_state(state, tip);
            }
            Some("quit") => return true,
            other => tracing::debug!(?other, "unknown page message"),
        }
        false
    }

    fn set_state(&mut self, state: &str, tooltip: &str) {
        if self.state != state {
            self.state = state.to_owned();
            let _ = self.tray.set_icon(Some(state_icon(state)));
            self.lock.set_checked(state == "locked");
        }
        let _ = self.tray.set_tooltip(Some(tooltip));
    }

    /// A request of the host's own (the tray menu); its answer reaches the page, which ignores
    /// an id it did not send.
    fn request(&mut self, method: &str, params: serde_json::Value) {
        self.next_id += 1;
        let mut req = serde_json::json!({ "id": self.next_id, "method": method });
        if !params.is_null() {
            req["params"] = params;
        }
        let _ = self.out.send(Out::Line(req.to_string()));
    }

    fn show(&mut self, view: &str) {
        if !self.loaded {
            self.pending_view = Some(view.to_owned());
            return;
        }
        self.window.set_visible(true);
        self.window.set_minimized(false);
        self.window.set_focus();
        if !view.is_empty() {
            let arg = serde_json::to_string(view).unwrap_or_default();
            self.js(&format!(
                "window.ferryBridge && window.ferryBridge.show({arg})"
            ));
        }
    }

    fn js(&self, script: &str) {
        if let Err(e) = self.webview.evaluate_script(script) {
            tracing::debug!(error = %e, "evaluate_script");
        }
    }
}

// --- the pipe ---------------------------------------------------------------------------------

fn pipe_thread(proxy: EventLoopProxy<UserEvent>, mut rx: mpsc::UnboundedReceiver<Out>) {
    let rt = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            tracing::error!(error = %e, "no runtime for the pipe");
            return;
        }
    };
    rt.block_on(async move {
        let name = pipe_name();
        let mut announced_down = false;
        loop {
            let pipe = match ClientOptions::new().open(&name) {
                Ok(p) => p,
                Err(_) => {
                    if !announced_down {
                        let _ = proxy.send_event(UserEvent::Connected(false));
                        announced_down = true;
                    }
                    // Wait a second, but stay responsive: a page reload asks to reconnect,
                    // and lines sent while ferryd is away are dropped (the page times them out).
                    let deadline = tokio::time::sleep(Duration::from_secs(1));
                    tokio::pin!(deadline);
                    loop {
                        tokio::select! {
                            () = &mut deadline => break,
                            m = rx.recv() => if m.is_none() { return },
                        }
                    }
                    continue;
                }
            };
            tracing::info!("connected to ferryd");
            let _ = proxy.send_event(UserEvent::Connected(true));
            let (r, mut w) = tokio::io::split(pipe);
            let mut lines = BufReader::new(r).lines();
            loop {
                tokio::select! {
                    line = lines.next_line() => match line {
                        Ok(Some(l)) => {
                            let _ = proxy.send_event(UserEvent::Line(l));
                        }
                        _ => break,
                    },
                    m = rx.recv() => match m {
                        None => return,
                        Some(Out::Reconnect) => break,
                        Some(Out::Line(mut l)) => {
                            l.push('\n');
                            if w.write_all(l.as_bytes()).await.is_err() {
                                break;
                            }
                        }
                    },
                }
            }
            tracing::info!("ferryd connection ended");
            let _ = proxy.send_event(UserEvent::Connected(false));
            announced_down = true;
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
    });
}

// --- assets -----------------------------------------------------------------------------------

/// `web/` and `plugin/` next to the executable (an installed copy), else in the source tree
/// (a `cargo run`).
fn asset_dirs() -> (PathBuf, PathBuf) {
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    if let Some(d) = &exe_dir
        && d.join("web").join("index.html").is_file()
    {
        return (d.join("web"), d.join("plugin"));
    }
    let src = Path::new(env!("CARGO_MANIFEST_DIR"));
    (src.join("web"), src.join("..").join("..").join("plugin"))
}

/// `/plugin/<file>` from the plugin, anything else from `web/`. No `..`, nothing absolute.
fn serve(web: &Path, plugin: &Path, req: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = req.uri().path().trim_start_matches('/');
    let path = if path.is_empty() { "index.html" } else { path };
    let rel = Path::new(path);
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return status(400);
    }
    let file = match rel.strip_prefix("plugin") {
        Ok(rest) => plugin.join(rest),
        Err(_) => web.join(rel),
    };
    match std::fs::read(&file) {
        Ok(bytes) => Response::builder()
            .header(CONTENT_TYPE, mime_of(&file))
            .header("Cache-Control", "no-store")
            .body(Cow::Owned(bytes))
            .unwrap_or_else(|_| status(500)),
        Err(_) => {
            tracing::debug!(file = %file.display(), "not found");
            status(404)
        }
    }
}

fn status(code: u16) -> Response<Cow<'static, [u8]>> {
    let mut r = Response::new(Cow::Borrowed(&[][..]));
    *r.status_mut() = wry::http::StatusCode::from_u16(code)
        .unwrap_or(wry::http::StatusCode::INTERNAL_SERVER_ERROR);
    r
}

fn mime_of(p: &Path) -> &'static str {
    match p.extension().and_then(|e| e.to_str()).unwrap_or("") {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "json" => "application/json",
        _ => "application/octet-stream",
    }
}

// --- the icon ---------------------------------------------------------------------------------

/// The tray icon: a disc in the state's colour around two linked screens.
fn state_icon(state: &str) -> Icon {
    const N: u32 = 32;
    let (r, g, b) = match state {
        "ready" => (0x2e, 0xa0, 0x43),
        "away" => (0x1f, 0x6f, 0xeb),
        "controlled" => (0x8a, 0x3f, 0xfc),
        "locked" => (0xd9, 0x7b, 0x00),
        "attention" => (0xda, 0x36, 0x33),
        "idle" => (0x60, 0x6c, 0x7a),
        _ => (0x8c, 0x8c, 0x8c),
    };
    let mut px = vec![0u8; (N * N * 4) as usize];
    let c = (N as f32 - 1.0) / 2.0;
    for y in 0..N {
        for x in 0..N {
            let (fx, fy) = (x as f32, y as f32);
            let d = ((fx - c).powi(2) + (fy - c).powi(2)).sqrt();
            let i = ((y * N + x) * 4) as usize;
            // two small screens, white, side by side, joined by a bar
            let screen_l = (7..=14).contains(&x) && (10..=19).contains(&y);
            let screen_r = (17..=24).contains(&x) && (10..=19).contains(&y);
            let bar = (14..=17).contains(&x) && (14..=15).contains(&y);
            let inner_l = (9..=12).contains(&x) && (12..=17).contains(&y);
            let inner_r = (19..=22).contains(&x) && (12..=17).contains(&y);
            let white = (screen_l || screen_r || bar) && !(inner_l || inner_r);
            let alpha = (15.5 - d).clamp(0.0, 1.0);
            if alpha > 0.0 {
                let (pr, pg, pb) = if white { (255, 255, 255) } else { (r, g, b) };
                px[i] = pr;
                px[i + 1] = pg;
                px[i + 2] = pb;
                px[i + 3] = (alpha * 255.0) as u8;
            }
        }
    }
    Icon::from_rgba(px, N, N).expect("a 32x32 RGBA icon")
}

// --- logging ----------------------------------------------------------------------------------

/// `%LOCALAPPDATA%\ferry\ferry-ui.log`: a windows-subsystem program has no console.
fn init_logging() {
    let Some(dir) = std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("ferry")) else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("ferry-ui.log"))
    else {
        return;
    };
    let _ = tracing_subscriber::fmt()
        .with_writer(std::sync::Mutex::new(file))
        .with_ansi(false)
        .with_target(false)
        .try_init();
}

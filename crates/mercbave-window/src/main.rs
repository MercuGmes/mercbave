//! MercBave window: Servo renders pages, `mercbave-core` decides what loads.
//!
//! The browser UI (tabs, address bar, shield) is an HTML page rendered by a
//! second Servo view at the top of the window. It talks to this host through
//! `mercbave://cmd/...` navigations, which the host intercepts and cancels, and
//! the host talks back by calling `window.mb.update(...)` in that page.
//!
//! Usage: `mercbave-window [address] [filter-list.txt]`
#![cfg_attr(windows, windows_subsystem = "windows")]

use std::cell::{Cell, RefCell};
use std::error::Error;
use std::rc::{Rc, Weak};

use euclid::default::{Point2D, Rect, Size2D};
use euclid::Scale;
use mercbave_core::{Bookmarks, History, resolve_input, Decision, PrivacyEngine, ResourceKind, SearchEngine};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde_json::json;
use servo::{
    Code, CreateNewWebViewRequest, DevicePoint, EventLoopWaker, InputEvent, Key, KeyState, KeyboardEvent, LoadStatus, Location,
    Modifiers, MouseButton, MouseButtonAction, MouseButtonEvent, MouseMoveEvent, NamedKey,
    NavigationRequest, OffscreenRenderingContext, RenderingContext, Servo, ServoBuilder, WebResourceLoad,
    WebResourceResponse, WebView, WebViewBuilder, WebViewDelegate, WheelDelta, WheelEvent, WheelMode,
    WindowRenderingContext,
};
use url::Url;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton as WinitButton, MouseScrollDelta, WindowEvent, Ime};
use winit::event_loop::{ActiveEventLoop, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, ModifiersState, NamedKey as WNamed, PhysicalKey};
use winit::raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Window, WindowId};

/// Height of the browser UI strip, in CSS pixels. Must match `ui/chrome.html`.
const CHROME_CSS_PX: f32 = 88.0;

const CHROME_HTML: &str = include_str!("../ui/chrome.html");
const INTERNAL_HTML: &str = include_str!("../ui/internal.html");
const NEWTAB_HTML: &str = include_str!("../ui/newtab.html");

fn data_url(html: &str) -> Url {
    Url::parse(&format!("data:text/html;charset=utf-8,{}", utf8_percent_encode(html, NON_ALPHANUMERIC))).unwrap()
}

fn data_dir() -> std::path::PathBuf {
    let base = std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("XDG_DATA_HOME"))
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/share")))
        .unwrap_or_else(|| std::path::PathBuf::from("."));
    let dir = base.join("MercBave");
    let _ = std::fs::create_dir_all(&dir);
    dir
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

const DEFAULT_FILTERS: &str = include_str!("../filters/default.txt");

fn main() -> Result<(), Box<dyn Error>> {
    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("failed to install crypto provider");

    let mut args = std::env::args().skip(1);
    let start = match args.next() {
        Some(input) => Some(resolve_input(&input, &SearchEngine::DUCKDUCKGO).ok_or("empty address")?.url().clone()),
        None => None,
    };
    let mut privacy = PrivacyEngine::from_rules(DEFAULT_FILTERS.lines());
    if let Some(path) = args.next() {
        let text = std::fs::read_to_string(&path)?;
        privacy = PrivacyEngine::from_rules(DEFAULT_FILTERS.lines().chain(text.lines()));
        eprintln!("mercbave: loaded filter list {path}");
    }

    let event_loop = EventLoop::with_user_event().build()?;
    let mut app = App::Initial { waker: Waker(event_loop.create_proxy()), start, privacy: Some(privacy) };
    event_loop.run_app(&mut app)?;
    Ok(())
}

struct Tab {
    id: u64,
    webview: WebView,
    url: String,
    title: String,
    loading: bool,
    blocked: u64,
    blocked_urls: std::collections::HashSet<String>,
    can_back: bool,
    can_forward: bool,
}

struct AppState {
    window: Window,
    servo: Servo,
    window_ctx: Rc<WindowRenderingContext>,
    chrome_ctx: Rc<OffscreenRenderingContext>,
    content_ctx: Rc<OffscreenRenderingContext>,
    chrome: RefCell<Option<WebView>>,
    chrome_ready: Cell<bool>,
    tabs: RefCell<Vec<Tab>>,
    active: Cell<usize>,
    next_id: Cell<u64>,
    privacy: RefCell<PrivacyEngine>,
    cursor: Cell<DevicePoint>,
    mods: Cell<ModifiersState>,
    keys_to_chrome: Cell<bool>,
    zoom: Cell<f32>,
    history: RefCell<History>,
    bookmarks: RefCell<Bookmarks>,
    me: RefCell<Weak<AppState>>,
}

fn shown_url(url: &str) -> &str {
    if url.starts_with("data:") || url == "about:blank" { "" } else { url }
}

fn kind_of(destination: &str) -> ResourceKind {
    match destination {
        "Document" | "Frame" | "IFrame" => ResourceKind::Document,
        "Script" | "Worker" | "SharedWorker" | "ServiceWorker" | "AudioWorklet" | "PaintWorklet" => ResourceKind::Script,
        "Image" => ResourceKind::Image,
        "Style" => ResourceKind::Stylesheet,
        "None" => ResourceKind::Xhr, // fetch()/XMLHttpRequest carry no destination
        _ => ResourceKind::Other,
    }
}

impl AppState {
    fn scale(&self) -> f32 {
        self.window.scale_factor() as f32
    }
    fn chrome_px(&self) -> u32 {
        (CHROME_CSS_PX * self.scale()).round() as u32
    }
    fn content_size(&self) -> winit::dpi::PhysicalSize<u32> {
        let s = self.window.inner_size();
        winit::dpi::PhysicalSize::new(s.width.max(1), s.height.saturating_sub(self.chrome_px()).max(1))
    }
    fn chrome_size(&self) -> winit::dpi::PhysicalSize<u32> {
        winit::dpi::PhysicalSize::new(self.window.inner_size().width.max(1), self.chrome_px().max(1))
    }
    fn chrome(&self) -> Option<WebView> {
        self.chrome.borrow().clone()
    }
    fn is_chrome(&self, wv: &WebView) -> bool {
        self.chrome.borrow().as_ref().is_some_and(|c| c.id() == wv.id())
    }
    fn active_webview(&self) -> Option<WebView> {
        self.tabs.borrow().get(self.active.get()).map(|t| t.webview.clone())
    }

    fn with_tab<R>(&self, wv: &WebView, f: impl FnOnce(&mut Tab) -> R) -> Option<R> {
        let mut tabs = self.tabs.borrow_mut();
        tabs.iter_mut().find(|t| t.webview.id() == wv.id()).map(f)
    }

    /// Sends the current tab list and toolbar state to the UI page.
    fn push_state(&self) {
        let (Some(chrome), true) = (self.chrome(), self.chrome_ready.get()) else { return };
        let tabs = self.tabs.borrow();
        let Some(cur) = tabs.get(self.active.get()) else { return };
        let state = json!({
            "tabs": tabs.iter().enumerate().map(|(i, t)| json!({
                "id": t.id, "title": t.title, "url": shown_url(&t.url),
                "active": i == self.active.get(), "loading": t.loading,
            })).collect::<Vec<_>>(),
            "url": shown_url(&cur.url),
            "canBack": cur.can_back, "canForward": cur.can_forward,
            "loading": cur.loading, "blocked": cur.blocked,
        });
        chrome.evaluate_javascript(format!("window.mb&&window.mb.update({state})"), |_| {});
    }

    fn newtab_html(&self) -> String {
        let marks: String = self
            .bookmarks
            .borrow()
            .iter()
            .take(12)
            .map(|(u, t)| {
                let label = if t.is_empty() { u.as_str() } else { t.as_str() };
                format!("<a href=\"{}\"><b>{}</b><i>{}</i></a>", html_escape(u), html_escape(&label.chars().take(1).collect::<String>().to_uppercase()), html_escape(label))
            })
            .collect();
        NEWTAB_HTML.replace("<!--MARKS-->", &marks)
    }

    fn internal_page(&self, title: &str, body: &str) -> Url {
        data_url(&INTERNAL_HTML.replace("<!--TITLE-->", &html_escape(title)).replace("<!--BODY-->", body))
    }

    fn open_library(&self) {
        let rows = |items: Vec<(String, String)>| -> String {
            if items.is_empty() {
                return "<p class=\"empty\">Nada por aquí todavía.</p>".into();
            }
            items
                .iter()
                .map(|(u, t)| {
                    let label = if t.is_empty() { u } else { t };
                    format!("<a class=\"row\" href=\"{}\"><b>{}</b><i>{}</i></a>", html_escape(u), html_escape(label), html_escape(u))
                })
                .collect()
        };
        let marks = rows(self.bookmarks.borrow().iter().cloned().collect());
        let hist = rows(self.history.borrow().search("").iter().take(200).map(|e| (e.url.clone(), e.title.clone())).collect());
        let body = format!(
            "<h1>Biblioteca</h1><p class=\"sub\">Tus marcadores y lo que más visitas. Todo se guarda solo en este equipo.</p>\
             <input id=\"q\" placeholder=\"Filtrar\" autocomplete=\"off\"><h2>Marcadores</h2>{marks}<h2>Historial</h2>{hist}"
        );
        self.open_tab(Some(self.internal_page("Biblioteca", &body)));
    }

    fn open_privacy(&self) {
        let (n, urls): (u64, Vec<String>) = {
            let tabs = self.tabs.borrow();
            match tabs.get(self.active.get()) {
                Some(t) => {
                    let mut v: Vec<String> = t.blocked_urls.iter().cloned().collect();
                    v.sort();
                    (t.blocked, v)
                }
                None => (0, vec![]),
            }
        };
        let list: String = if urls.is_empty() {
            "<p class=\"empty\">No se bloqueó nada en la pestaña anterior.</p>".into()
        } else {
            urls.iter().map(|u| format!("<div class=\"row\"><i>{}</i></div>", html_escape(u))).collect()
        };
        let body = format!(
            "<h1>Privacidad</h1><p class=\"sub\">Lo que MercBave frenó en la pestaña desde la que abriste esto.</p>\
             <div class=\"big\">{n}</div><p class=\"sub\">recursos bloqueados</p><h2>Bloqueados</h2>{list}\
             <h2>Protecciones activas</h2><div class=\"row\"><b>Bloqueo de rastreadores y anuncios</b><i>Filtros propios, sin enviar nada a terceros</i></div>\
             <div class=\"row\"><b>HTTPS por defecto</b><i>Las direcciones http se suben a https</i></div>"
        );
        self.open_tab(Some(self.internal_page("Privacidad", &body)));
    }

    fn toggle_bookmark(&self) {
        let (url, title) = {
            let tabs = self.tabs.borrow();
            let Some(t) = tabs.get(self.active.get()) else { return };
            (t.url.clone(), t.title.clone())
        };
        let Ok(url) = Url::parse(&url) else { return };
        if !matches!(url.scheme(), "http" | "https") {
            return;
        }
        {
            let mut b = self.bookmarks.borrow_mut();
            if !b.remove(&url) {
                b.add(&url, &title);
            }
            let _ = b.save(&data_dir().join("bookmarks.json"));
        }
    }

    fn set_zoom(&self, z: f32) {
        let z = z.clamp(0.3, 5.0);
        self.zoom.set(z);
        for t in self.tabs.borrow().iter() {
            t.webview.set_page_zoom(z);
        }
    }

    fn update_window_title(&self) {
        let tabs = self.tabs.borrow();
        if let Some(t) = tabs.get(self.active.get()) {
            let name = if t.title.is_empty() { "Nueva pestaña" } else { &t.title };
            self.window.set_title(&format!("{name} - MercBave"));
        }
    }

    fn new_webview(&self, url: Url) -> WebView {
        let me = self.me.borrow().upgrade().expect("app state alive");
        WebViewBuilder::new(&self.servo, self.content_ctx.clone())
            .url(url)
            .hidpi_scale_factor(Scale::new(self.scale()))
            .delegate(me)
            .build()
    }

    fn open_tab(&self, url: Option<Url>) {
        let blank = url.is_none();
        let url = url.unwrap_or_else(|| data_url(&self.newtab_html()));
        let webview = self.new_webview(url.clone());
        self.adopt_tab(webview, url, blank);
    }

    fn adopt_tab(&self, webview: WebView, url: Url, blank: bool) {
        if let Some(prev) = self.active_webview() {
            prev.hide();
        }
        webview.show();
        let id = self.next_id.get();
        self.next_id.set(id + 1);
        let mut tabs = self.tabs.borrow_mut();
        tabs.push(Tab {
            id,
            webview,
            url: if blank { String::new() } else { url.to_string() },
            title: String::new(),
            loading: true,
            blocked: 0,
            blocked_urls: Default::default(),
            can_back: false,
            can_forward: false,
        });
        self.active.set(tabs.len() - 1);
        drop(tabs);
        self.update_window_title();
        self.push_state();
        if blank {
            self.focus_address();
        }
        self.window.request_redraw();
    }

    fn activate(&self, id: u64) {
        let idx = self.tabs.borrow().iter().position(|t| t.id == id);
        let Some(idx) = idx else { return };
        if let Some(prev) = self.active_webview() {
            prev.hide();
        }
        self.active.set(idx);
        if let Some(wv) = self.active_webview() {
            wv.show();
        }
        self.keys_to_chrome.set(false);
        self.update_window_title();
        self.push_state();
        self.window.request_redraw();
    }

    fn close_tab(&self, id: u64) {
        if self.tabs.borrow().len() <= 1 {
            // Closing the last tab leaves a fresh one, like every other browser.
            self.open_tab(None);
        }
        let mut tabs = self.tabs.borrow_mut();
        let Some(idx) = tabs.iter().position(|t| t.id == id) else { return };
        let was_active = idx == self.active.get();
        let closed = tabs.remove(idx);
        closed.webview.hide();
        let active = if idx < self.active.get() { self.active.get() - 1 } else { self.active.get() };
        self.active.set(active.min(tabs.len() - 1));
        let next = tabs[self.active.get()].webview.clone();
        drop(tabs);
        if was_active {
            next.show();
        }
        self.update_window_title();
        self.push_state();
        self.window.request_redraw();
    }

    fn navigate_input(&self, input: &str) {
        let Some(resolved) = resolve_input(input, &SearchEngine::DUCKDUCKGO) else { return };
        let target = resolved.url().clone();
        let target = match self.privacy.borrow_mut().check(&target, &target, ResourceKind::Document) {
            Decision::UpgradeToHttps(u) => u,
            _ => target,
        };
        if let Some(wv) = self.active_webview() {
            wv.load(target);
        }
        self.keys_to_chrome.set(false);
    }

    fn focus_address(&self) {
        self.keys_to_chrome.set(true);
        if let Some(c) = self.chrome() {
            c.evaluate_javascript("window.mb&&window.mb.focusAddress()", |_| {});
        }
    }

    fn blur_address(&self) {
        self.keys_to_chrome.set(false);
        if let Some(c) = self.chrome() {
            c.evaluate_javascript("document.getElementById('omni').blur()", |_| {});
        }
    }

    /// Runs a command sent by the UI page (`mercbave://cmd/<name>?v=<arg>`).
    fn command(&self, url: &Url) {
        let name = url.path().trim_start_matches('/');
        let arg = url.query_pairs().find(|(k, _)| k == "v").map(|(_, v)| v.into_owned());
        let active = self.active_webview();
        match (name, arg) {
            ("back", _) => {
                if let Some(wv) = active {
                    wv.go_back(1);
                }
            }
            ("forward", _) => {
                if let Some(wv) = active {
                    wv.go_forward(1);
                }
            }
            ("reload", _) => {
                if let Some(wv) = active {
                    wv.reload();
                }
            }
            ("stop", _) => {
                if let Some(wv) = active {
                    wv.evaluate_javascript("window.stop()", |_| {});
                }
            }
            ("go", Some(v)) => self.navigate_input(&v),
            ("newtab", _) => self.open_tab(None),
            ("menu", _) => self.open_library(),
            ("shield", _) => self.open_privacy(),
            ("close", Some(v)) => {
                if let Ok(id) = v.parse() {
                    self.close_tab(id)
                }
            }
            ("activate", Some(v)) => {
                if let Ok(id) = v.parse() {
                    self.activate(id)
                }
            }
            _ => {}
        }
    }

    fn paint(&self) {
        let size = self.window.inner_size();
        let (w, h) = (size.width as i32, size.height as i32);
        let ch = self.chrome_px() as i32;
        if let Some(c) = self.chrome() {
            c.paint();
        }
        if let Some(wv) = self.active_webview() {
            wv.paint();
        }
        let gl = self.window_ctx.glow_gl_api();
        // GL's origin is the bottom-left corner, so the UI strip sits at the top (high y).
        if let Some(blit) = self.chrome_ctx.render_to_parent_callback() {
            blit(&gl, Rect::new(Point2D::new(0, h - ch), Size2D::new(w, ch)));
        }
        if let Some(blit) = self.content_ctx.render_to_parent_callback() {
            blit(&gl, Rect::new(Point2D::new(0, 0), Size2D::new(w, h - ch)));
        }
        self.window_ctx.present();
    }

    fn resize_views(&self) {
        if let Some(c) = self.chrome() {
            c.resize(self.chrome_size());
        }
        if let Some(wv) = self.active_webview() {
            wv.resize(self.content_size());
        }
    }

    /// Route a point in window coordinates to (chrome?, point in that view).
    fn route(&self, p: DevicePoint) -> (bool, DevicePoint) {
        let ch = self.chrome_px() as f32;
        if p.y < ch { (true, p) } else { (false, DevicePoint::new(p.x, p.y - ch)) }
    }

    fn send_input(&self, to_chrome: bool, event: InputEvent) {
        let target = if to_chrome { self.chrome() } else { self.active_webview() };
        if let Some(wv) = target {
            wv.notify_input_event(event);
        }
    }
}

impl WebViewDelegate for AppState {
    fn notify_new_frame_ready(&self, _: WebView) {
        self.window.request_redraw();
    }

    fn request_create_new(&self, _parent: WebView, request: CreateNewWebViewRequest) {
        // target=_blank and window.open() become ordinary tabs.
        let me = self.me.borrow().upgrade().expect("app state alive");
        let webview = request
            .builder(self.content_ctx.clone())
            .hidpi_scale_factor(Scale::new(self.scale()))
            .delegate(me)
            .build();
        let url = webview.url().unwrap_or_else(|| Url::parse("about:blank").unwrap());
        self.adopt_tab(webview, url, false);
    }

    fn notify_closed(&self, wv: WebView) {
        let id = self.tabs.borrow().iter().find(|t| t.webview.id() == wv.id()).map(|t| t.id);
        if let Some(id) = id {
            self.close_tab(id);
        }
    }

    fn notify_url_changed(&self, wv: WebView, url: Url) {
        if self.with_tab(&wv, |t| t.url = url.to_string()).is_some() {
            self.push_state();
        }
    }

    fn notify_page_title_changed(&self, wv: WebView, title: Option<String>) {
        if self.with_tab(&wv, |t| t.title = title.unwrap_or_default()).is_some() {
            self.update_window_title();
            self.push_state();
        }
    }

    fn notify_load_status_changed(&self, wv: WebView, status: LoadStatus) {
        if self.is_chrome(&wv) {
            if matches!(status, LoadStatus::Complete) {
                self.chrome_ready.set(true);
                self.push_state();
            }
            return;
        }
        if matches!(status, LoadStatus::Complete) {
            if let (Some(url), title) = (wv.url(), wv.page_title().unwrap_or_default()) {
                if matches!(url.scheme(), "http" | "https") {
                    let mut h = self.history.borrow_mut();
                    h.record(&url, &title);
                    let _ = h.save(&data_dir().join("history.json"));
                }
            }
        }
        let loading = !matches!(status, LoadStatus::Complete | LoadStatus::Stopped);
        if self.with_tab(&wv, |t| t.loading = loading).is_some() {
            self.push_state();
        }
    }

    fn notify_history_changed(&self, wv: WebView, entries: Vec<Url>, current: usize) {
        let changed = self.with_tab(&wv, |t| {
            t.can_back = current > 0;
            t.can_forward = current + 1 < entries.len();
        });
        if changed.is_some() {
            self.push_state();
        }
    }

    fn request_navigation(&self, wv: WebView, req: NavigationRequest) {
        if self.is_chrome(&wv) {
            match req.url.scheme() {
                "mercbave" => {
                    let url = req.url.clone();
                    req.deny();
                    self.command(&url);
                }
                "data" => req.allow(),
                _ => req.deny(),
            }
            return;
        }
        // HTTPS-by-default for links and redirects too.
        if req.url.scheme() == "http" {
            let url = req.url.clone();
            if let Decision::UpgradeToHttps(secure) = self.privacy.borrow_mut().check(&url, &url, ResourceKind::Document) {
                req.deny();
                wv.load(secure);
                return;
            }
        }
        req.allow();
    }

    fn load_web_resource(&self, wv: WebView, load: WebResourceLoad) {
        if self.is_chrome(&wv) {
            return;
        }
        let req = load.request();
        if req.is_for_main_frame {
            // A new page starts a fresh shield count; the page itself is never blocked.
            if self.with_tab(&wv, |t| { t.blocked = 0; t.blocked_urls.clear(); }).is_some() {
                self.push_state();
            }
            return;
        }
        let url = req.url.clone().into_url();
        let source = wv.url().unwrap_or_else(|| url.clone());
        let kind = kind_of(&format!("{:?}", req.destination));
        let decision = self.privacy.borrow_mut().check(&url, &source, kind);
        if decision == Decision::Block {
            load.intercept(WebResourceResponse::new(url.clone())).cancel();
            self.with_tab(&wv, |t| { if t.blocked_urls.insert(url.to_string()) { t.blocked += 1; } });
            self.push_state();
        }
    }
}

enum App {
    Initial { waker: Waker, start: Option<Url>, privacy: Option<PrivacyEngine> },
    Running(Rc<AppState>),
}

impl ApplicationHandler<WakerEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let App::Initial { waker, start, privacy } = self else { return };

        let display_handle = event_loop.display_handle().expect("no display handle");
        let window = event_loop
            .create_window(
                Window::default_attributes()
                    .with_title("MercBave")
                    .with_inner_size(LogicalSize::new(1280.0, 800.0)),
            )
            .expect("failed to create window");
        window.set_ime_allowed(true);
        if let Ok(img) = image::load_from_memory(include_bytes!("../assets/icon.png")) {
            let img = img.resize(64, 64, image::imageops::FilterType::Lanczos3).to_rgba8();
            let (w, h) = img.dimensions();
            if let Ok(icon) = winit::window::Icon::from_rgba(img.into_raw(), w, h) {
                window.set_window_icon(Some(icon));
            }
        }
        let window_handle = window.window_handle().expect("no window handle");
        let window_ctx = Rc::new(
            WindowRenderingContext::new(display_handle, window_handle, window.inner_size())
                .expect("could not create rendering context"),
        );
        let _ = window_ctx.make_current();

        let scale = window.scale_factor() as f32;
        let size = window.inner_size();
        let ch = ((CHROME_CSS_PX * scale).round() as u32).max(1);
        let chrome_ctx = Rc::new(window_ctx.offscreen_context(winit::dpi::PhysicalSize::new(size.width.max(1), ch)));
        let content_ctx = Rc::new(
            window_ctx.offscreen_context(winit::dpi::PhysicalSize::new(size.width.max(1), size.height.saturating_sub(ch).max(1))),
        );

        let servo = ServoBuilder::default().event_loop_waker(Box::new(waker.clone())).build();
        servo.setup_logging();

        let state = Rc::new(AppState {
            window,
            servo,
            window_ctx,
            chrome_ctx,
            content_ctx,
            chrome: RefCell::new(None),
            chrome_ready: Cell::new(false),
            tabs: RefCell::new(Vec::new()),
            active: Cell::new(0),
            next_id: Cell::new(1),
            privacy: RefCell::new(privacy.take().expect("privacy engine")),
            cursor: Cell::new(DevicePoint::default()),
            mods: Cell::new(ModifiersState::empty()),
            keys_to_chrome: Cell::new(false),
            zoom: Cell::new(1.0),
            history: RefCell::new(History::load(&data_dir().join("history.json")).unwrap_or_default()),
            bookmarks: RefCell::new(Bookmarks::load(&data_dir().join("bookmarks.json")).unwrap_or_default()),
            me: RefCell::new(Weak::new()),
        });
        *state.me.borrow_mut() = Rc::downgrade(&state);

        let chrome = WebViewBuilder::new(&state.servo, state.chrome_ctx.clone())
            .url(data_url(CHROME_HTML))
            .hidpi_scale_factor(Scale::new(scale))
            .delegate(state.clone())
            .build();
        *state.chrome.borrow_mut() = Some(chrome);

        // HTTPS-by-default also applies to the first page.
        let first = start.take().map(|u| match state.privacy.borrow_mut().check(&u, &u, ResourceKind::Document) {
            Decision::UpgradeToHttps(s) => s,
            _ => u,
        });
        state.open_tab(first);
        *self = App::Running(state);
    }

    fn user_event(&mut self, _: &ActiveEventLoop, _: WakerEvent) {
        if let App::Running(s) = self {
            s.servo.spin_event_loop();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let App::Running(state) = self else { return };
        state.servo.spin_event_loop();

        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::RedrawRequested => state.paint(),
            WindowEvent::Resized(_) => {
                state.resize_views();
                state.window.request_redraw();
            }
            WindowEvent::ModifiersChanged(m) => state.mods.set(m.state()),
            WindowEvent::CursorMoved { position: PhysicalPosition { x, y }, .. } => {
                let p = DevicePoint::new(x as f32, y as f32);
                state.cursor.set(p);
                let (chrome, local) = state.route(p);
                state.send_input(chrome, InputEvent::MouseMove(MouseMoveEvent::new(local.into())));
            }
            WindowEvent::MouseInput { state: st, button, .. } => {
                let (chrome, local) = state.route(state.cursor.get());
                if st == ElementState::Pressed {
                    if chrome {
                        state.keys_to_chrome.set(true);
                    } else if state.keys_to_chrome.get() {
                        state.blur_address();
                    }
                }
                let action = if st == ElementState::Pressed { MouseButtonAction::Down } else { MouseButtonAction::Up };
                let button = match button {
                    WinitButton::Left => MouseButton::Primary,
                    WinitButton::Right => MouseButton::Secondary,
                    WinitButton::Middle => MouseButton::Auxiliary,
                    WinitButton::Back => MouseButton::Back,
                    WinitButton::Forward => MouseButton::Forward,
                    WinitButton::Other(n) => MouseButton::Other(n),
                };
                state.send_input(chrome, InputEvent::MouseButton(MouseButtonEvent::new(action, button, local.into())));
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let (chrome, local) = state.route(state.cursor.get());
                let (dx, dy, mode) = match delta {
                    MouseScrollDelta::LineDelta(dx, dy) => ((dx * 76.0) as f64, (dy * 76.0) as f64, WheelMode::DeltaLine),
                    MouseScrollDelta::PixelDelta(d) => (d.x, d.y, WheelMode::DeltaPixel),
                };
                state.send_input(
                    chrome,
                    InputEvent::Wheel(WheelEvent::new(
                        WheelDelta { x: dx, y: dy, z: 0.0, mode },
                        local.into(),
                        to_servo_mods(state.mods.get()),
                    )),
                );
            }
            WindowEvent::Ime(Ime::Commit(text)) => {
                for ch in text.chars() {
                    for st in [KeyState::Down, KeyState::Up] {
                        let ev = KeyboardEvent::new_without_event(
                            st,
                            Key::Character(ch.to_string()),
                            Code::Unidentified,
                            Location::Standard,
                            Modifiers::empty(),
                            false,
                            true,
                        );
                        state.send_input(state.keys_to_chrome.get(), InputEvent::Keyboard(ev));
                    }
                }
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let pressed = event.state == ElementState::Pressed;
                let mods = state.mods.get();
                if pressed && handle_shortcut(state, &event.logical_key, mods) {
                    return;
                }
                if let Some(key) = to_servo_key(&event.logical_key) {
                    let ev = KeyboardEvent::new_without_event(
                        if pressed { KeyState::Down } else { KeyState::Up },
                        key,
                        match event.physical_key {
                            PhysicalKey::Code(c) => format!("{c:?}").parse::<Code>().unwrap_or(Code::Unidentified),
                            _ => Code::Unidentified,
                        },
                        Location::Standard,
                        to_servo_mods(mods),
                        event.repeat,
                        false,
                    );
                    state.send_input(state.keys_to_chrome.get(), InputEvent::Keyboard(ev));
                }
            }
            _ => {}
        }
    }
}

/// Browser-level shortcuts. Returns true when the key was consumed.
fn handle_shortcut(state: &AppState, key: &WKey, mods: ModifiersState) -> bool {
    let ctrl = mods.control_key();
    let active = state.active_webview();
    match key {
        WKey::Character(c) if ctrl => match c.to_lowercase().as_str() {
            "l" => state.focus_address(),
            "d" => state.toggle_bookmark(),
            "h" => state.open_library(),
            "t" => state.open_tab(None),
            "w" => {
                let id = state.tabs.borrow().get(state.active.get()).map(|t| t.id);
                if let Some(id) = id {
                    state.close_tab(id);
                }
            }
            "r" => {
                if let Some(wv) = active {
                    wv.reload();
                }
            }
            "+" | "=" => state.set_zoom(state.zoom.get() + 0.1),
            "-" | "_" => state.set_zoom(state.zoom.get() - 0.1),
            "0" => state.set_zoom(1.0),
            d if d.len() == 1 && d.chars().all(|c| ('1'..='9').contains(&c)) => {
                let n = d.parse::<usize>().unwrap();
                let len = state.tabs.borrow().len();
                let idx = if n == 9 { len - 1 } else { n - 1 };
                let id = state.tabs.borrow().get(idx).map(|t| t.id);
                if let Some(id) = id {
                    state.activate(id);
                }
            }
            _ => return false,
        },
        WKey::Named(WNamed::Tab) if ctrl => {
            let (len, cur) = (state.tabs.borrow().len(), state.active.get());
            let idx = if mods.shift_key() { (cur + len - 1) % len } else { (cur + 1) % len };
            let id = state.tabs.borrow().get(idx).map(|t| t.id);
            if let Some(id) = id {
                state.activate(id);
            }
        }
        WKey::Named(WNamed::F11) => {
            let on = state.window.fullscreen().is_none();
            state.window.set_fullscreen(on.then(|| winit::window::Fullscreen::Borderless(None)));
        }
        WKey::Named(WNamed::F5) => {
            if let Some(wv) = active {
                wv.reload();
            }
        }
        WKey::Named(WNamed::F6) => state.focus_address(),
        WKey::Named(WNamed::ArrowLeft) if mods.alt_key() => {
            if let Some(wv) = active {
                wv.go_back(1);
            }
        }
        WKey::Named(WNamed::ArrowRight) if mods.alt_key() => {
            if let Some(wv) = active {
                wv.go_forward(1);
            }
        }
        _ => return false,
    }
    true
}

fn to_servo_mods(m: ModifiersState) -> Modifiers {
    let mut out = Modifiers::empty();
    out.set(Modifiers::CONTROL, m.control_key());
    out.set(Modifiers::SHIFT, m.shift_key());
    out.set(Modifiers::ALT, m.alt_key());
    out.set(Modifiers::META, m.super_key());
    out
}

fn to_servo_key(key: &WKey) -> Option<Key> {
    Some(match key {
        WKey::Character(s) => Key::Character(s.to_string()),
        WKey::Named(n) => match n {
            WNamed::Space => Key::Character(" ".into()),
            WNamed::Enter => Key::Named(NamedKey::Enter),
            WNamed::Backspace => Key::Named(NamedKey::Backspace),
            WNamed::Delete => Key::Named(NamedKey::Delete),
            WNamed::Tab => Key::Named(NamedKey::Tab),
            WNamed::Escape => Key::Named(NamedKey::Escape),
            WNamed::ArrowLeft => Key::Named(NamedKey::ArrowLeft),
            WNamed::ArrowRight => Key::Named(NamedKey::ArrowRight),
            WNamed::ArrowUp => Key::Named(NamedKey::ArrowUp),
            WNamed::ArrowDown => Key::Named(NamedKey::ArrowDown),
            WNamed::Home => Key::Named(NamedKey::Home),
            WNamed::End => Key::Named(NamedKey::End),
            WNamed::PageUp => Key::Named(NamedKey::PageUp),
            WNamed::PageDown => Key::Named(NamedKey::PageDown),
            WNamed::Insert => Key::Named(NamedKey::Insert),
            WNamed::F1 => Key::Named(NamedKey::F1),
            WNamed::F2 => Key::Named(NamedKey::F2),
            WNamed::F3 => Key::Named(NamedKey::F3),
            WNamed::F4 => Key::Named(NamedKey::F4),
            WNamed::F7 => Key::Named(NamedKey::F7),
            WNamed::F8 => Key::Named(NamedKey::F8),
            WNamed::F9 => Key::Named(NamedKey::F9),
            WNamed::F10 => Key::Named(NamedKey::F10),
            _ => return None,
        },
        _ => return None,
    })
}

#[derive(Clone)]
struct Waker(EventLoopProxy<WakerEvent>);
#[derive(Debug)]
struct WakerEvent;

impl EventLoopWaker for Waker {
    fn clone_box(&self) -> Box<dyn EventLoopWaker> {
        Box::new(self.clone())
    }
    fn wake(&self) {
        let _ = self.0.send_event(WakerEvent);
    }
}

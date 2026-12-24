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
use mercbave_core::{Bookmarks, History, Settings, ACCENTS, resolve_input, Decision, PrivacyEngine, ResourceKind, SearchEngine};
use percent_encoding::{utf8_percent_encode, NON_ALPHANUMERIC};
use serde_json::json;
use servo::{
    Code, CreateNewWebViewRequest, DevicePoint, EventLoopWaker, InputEvent, Key, KeyState, KeyboardEvent, LoadStatus, Location,
    Modifiers, MouseButton, MouseButtonAction, MouseButtonEvent, MouseMoveEvent, NamedKey,
    NavigationRequest, OffscreenRenderingContext, RenderingContext, Servo, ServoBuilder, ServoDelegate, WebResourceLoad,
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
const MENU_W: f32 = 264.0;
const MENU_H: f32 = 300.0;

const CHROME_HTML: &str = include_str!("../ui/chrome.html");
const INTERNAL_HTML: &str = include_str!("../ui/internal.html");
const MENU_HTML: &str = include_str!("../ui/menu.html");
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

fn look_css(s: &Settings, chrome: bool) -> String {
    let (ad, al) = s.accent_colors();
    let (dark, light) = if chrome {
        (
            format!("--strip:#0d0e10;--surface:#1a1b1e;--surface-hover:#26272c;--field:#111214;--line:#2a2b30;--text:#ebe9e4;--muted:#85847f;--faint:#5b5a56;--accent:{ad};--accent-ink:#11140a;--danger:#ff7a66"),
            format!("--strip:#dedcd5;--surface:#f6f5f1;--surface-hover:#e9e7e0;--field:#eceae3;--line:#d3d1c9;--text:#1c1c1a;--muted:#6d6c66;--faint:#a09f98;--accent:{al};--accent-ink:#f6f9e8;--danger:#c2412d"),
        )
    } else {
        (
            format!("--bg:#141517;--field:#1c1d21;--line:#2c2d32;--text:#ebe9e4;--muted:#85847f;--accent:{ad}"),
            format!("--bg:#f2f1ec;--field:#fbfaf7;--line:#d6d4cb;--text:#1c1c1a;--muted:#6d6c66;--accent:{al}"),
        )
    };
    match s.theme.as_str() {
        "dark" => format!(":root{{color-scheme:dark;{dark}}}"),
        "light" => format!(":root{{color-scheme:light;{light}}}"),
        _ => format!(":root{{{dark}}}@media (prefers-color-scheme: light){{:root{{{light}}}}}"),
    }
}

fn favicon_uri(wv: &WebView) -> Option<String> {
    use base64::Engine as _;
    let f = wv.favicon()?;
    let (w, h) = (f.width, f.height);
    let d = f.data();
    let px = (w as usize) * (h as usize);
    let rgba: Vec<u8> = match format!("{:?}", f.format).as_str() {
        "RGBA8" if d.len() >= px * 4 => d[..px * 4].to_vec(),
        "BGRA8" if d.len() >= px * 4 => d[..px * 4].chunks(4).flat_map(|p| [p[2], p[1], p[0], p[3]]).collect(),
        "RGB8" if d.len() >= px * 3 => d[..px * 3].chunks(3).flat_map(|p| [p[0], p[1], p[2], 255]).collect(),
        "K8" if d.len() >= px => d[..px].iter().flat_map(|&v| [v, v, v, 255]).collect(),
        "KA8" if d.len() >= px * 2 => d[..px * 2].chunks(2).flat_map(|p| [p[0], p[0], p[0], p[1]]).collect(),
        _ => return None,
    };
    let img = image::DynamicImage::ImageRgba8(image::RgbaImage::from_raw(w, h, rgba)?)
        .resize(32, 32, image::imageops::FilterType::Triangle);
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(out.into_inner())))
}

const DEFAULT_FILTERS: &str = include_str!("../filters/default.txt");

static MULTIPROCESS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Estado del sandbox en esta sesión, para mostrarlo en Ajustes y Acerca de.
static SANDBOX: std::sync::OnceLock<Result<(), String>> = std::sync::OnceLock::new();

fn sandbox_status() -> &'static str {
    match SANDBOX.get() {
        Some(Ok(())) => "Activo",
        Some(Err(_)) => "No se pudo activar en este equipo",
        None => "Desactivado",
    }
}

/// Peticiones que no vienen de ninguna pestaña: ninguna puede leer el disco.
struct NoLocalFiles;

impl ServoDelegate for NoLocalFiles {
    fn load_web_resource(&self, load: WebResourceLoad) {
        if load.request().url.scheme() == "file" {
            let url = load.request().url.clone().into_url();
            load.intercept(WebResourceResponse::new(url)).cancel();
        }
    }
}

/// ¿`url` está en la misma carpeta (o por debajo) que la página local `page`?
fn inside_folder_of(page: &Url, url: &Url) -> bool {
    let folder = &page.path()[..page.path().rfind('/').map_or(0, |i| i + 1)];
    url.host_str() == page.host_str() && url.path().starts_with(folder)
}

fn without_fragment(url: &Url) -> String {
    let mut url = url.clone();
    url.set_fragment(None);
    url.into()
}

fn main() -> Result<(), Box<dyn Error>> {
    // Proceso hijo de contenido: Servo nos relanza con este argumento.
    let raw: Vec<String> = std::env::args().skip(1).collect();
    if raw.first().map(String::as_str) == Some("--content-process") {
        if let Some(token) = raw.get(1) {
            // Solo para las pruebas: anota qué puede hacer este proceso.
            if std::env::var_os("MERCBAVE_SANDBOX_LOG").is_some() {
                println!("{}", mercbave_sandbox::self_check());
            }
            servo::run_content_process(token.clone());
        }
        return Ok(());
    }
    let saved = Settings::load(&data_dir().join("settings.json")).unwrap_or_default();
    if saved.multiprocess || raw.iter().any(|a| a == "--multiproceso") {
        MULTIPROCESS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
    // El sandbox necesita que las páginas corran en procesos aparte.
    std::env::remove_var(mercbave_sandbox::ENV_SID);
    if cfg!(windows) && saved.sandbox && !raw.iter().any(|a| a == "--sin-sandbox") {
        let start = std::time::Instant::now();
        let prepared = mercbave_sandbox::prepare();
        if std::env::var_os("MERCBAVE_SANDBOX_LOG").is_some() {
            eprintln!("sandbox preparado en {:?}", start.elapsed());
        }
        let status = prepared.map(|sid| {
            std::env::set_var(mercbave_sandbox::ENV_SID, sid);
            MULTIPROCESS.store(true, std::sync::atomic::Ordering::Relaxed);
        });
        if let Err(error) = &status {
            eprintln!("mercbave: sin sandbox: {error}");
        }
        let _ = SANDBOX.set(status);
    }

    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("failed to install crypto provider");

    let mut args = std::env::args().skip(1).filter(|a| a != "--multiproceso" && a != "--sin-sandbox");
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
    icon: Option<String>,
    internal: bool,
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
    settings: RefCell<Settings>,
    menu: RefCell<Option<WebView>>,
    menu_ctx: RefCell<Option<Rc<OffscreenRenderingContext>>>,
    menu_open: Cell<bool>,
    menu_ready: Cell<bool>,
    menu_hover: Cell<bool>,
    swallow_release: Cell<bool>,
    user_nav: Cell<bool>,
    history: RefCell<History>,
    bookmarks: RefCell<Bookmarks>,
    me: RefCell<Weak<AppState>>,
    /// Archivos locales que la persona abrió a mano; solo esos se pueden leer.
    local_files: RefCell<std::collections::HashSet<String>>,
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
        self.chrome.borrow().as_ref().is_some_and(|c| c.id() == wv.id()) || self.is_menu(wv)
    }
    fn is_menu(&self, wv: &WebView) -> bool {
        self.menu.borrow().as_ref().is_some_and(|c| c.id() == wv.id())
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
                "active": i == self.active.get(), "loading": t.loading, "icon": t.icon,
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
        let s = self.settings.borrow();
        let action = if s.search == "brave" { "https://search.brave.com/search" } else { "https://duckduckgo.com/" };
        NEWTAB_HTML
            .replace("<!--MARKS-->", &marks)
            .replace("<!--LOOK-->", &format!("<style>{}</style>", look_css(&s, false)))
            .replace("https://duckduckgo.com/", action)
    }

    fn internal_page(&self, title: &str, body: &str) -> Url {
        data_url(
            &INTERNAL_HTML
                .replace("<!--TITLE-->", &html_escape(title))
                .replace("<!--LOOK-->", &format!("<style>{}</style>", look_css(&self.settings.borrow(), false)))
                .replace("<!--BODY-->", body),
        )
    }

    fn open_internal(&self, url: Url) {
        self.open_tab(Some(url));
        if let Some(t) = self.tabs.borrow_mut().last_mut() {
            t.internal = true;
        }
    }

    fn settings_page(&self) -> Url {
        let s = self.settings.borrow();
        let chip = |key: &str, val: &str, label: &str, cur: &str| {
            format!("<a class=\"chip{}\" href=\"mercbave://set/{key}/{val}\">{label}</a>", if cur == val { " on" } else { "" })
        };
        let onoff = |key: &str, on: bool| {
            let cur = if on { "on" } else { "off" };
            format!("{}{}", chip(key, "on", "Activado", cur), chip(key, "off", "Desactivado", cur))
        };
        let swatches: String = ACCENTS
            .iter()
            .map(|(n, d, _)| {
                format!("<a class=\"sw{}\" title=\"{n}\" style=\"background:{d}\" href=\"mercbave://set/accent/{n}\"></a>", if s.accent == *n { " on" } else { "" })
            })
            .collect();
        let body = format!(
            "<h1>Ajustes</h1><p class=\"sub\">Los cambios se aplican al momento y se guardan en este equipo.</p>\
             <h2>Buscador</h2><div class=\"chips\">{}{}</div>\
             <h2>Apariencia</h2><div class=\"chips\">{}{}{}</div><div class=\"chips sws\">{swatches}</div>\
             <h2>Privacidad</h2><p class=\"lbl\">Bloquear rastreadores y anuncios</p><div class=\"chips\">{}</div>\
             <p class=\"lbl\">Subir http a https automáticamente</p><div class=\"chips\">{}</div>\
             <p class=\"lbl\">Sandbox: las páginas se ejecutan sin acceso a tus archivos ni a la red (se aplica al reiniciar). Estado: {}</p><div class=\"chips\">{}</div>\
             <p class=\"lbl\">Aislar cada pestaña en su propio proceso (si una falla, no se cae todo; usa más memoria y abre algo más lento; se aplica al reiniciar)</p><div class=\"chips\">{}</div>\
             <h2>Datos</h2><div class=\"chips\"><a class=\"chip\" href=\"mercbave://clear/history\">Borrar historial</a><a class=\"chip\" href=\"mercbave://clear/bookmarks\">Borrar marcadores</a></div>",
            chip("search", "duckduckgo", "DuckDuckGo", &s.search),
            chip("search", "brave", "Brave Search", &s.search),
            chip("theme", "auto", "Automático", &s.theme),
            chip("theme", "dark", "Oscuro", &s.theme),
            chip("theme", "light", "Claro", &s.theme),
            onoff("blocker", s.blocker),
            onoff("https", s.https),
            sandbox_status(),
            onoff("sandbox", s.sandbox),
            onoff("multiprocess", s.multiprocess),
        );
        drop(s);
        self.internal_page("Ajustes", &body)
    }

    fn open_settings(&self) {
        self.open_internal(self.settings_page());
    }

    fn open_about(&self) {
        let body = format!(
            "<h1>MercBave</h1><p class=\"sub\">Versión {}</p>\
             <div class=\"row\"><b>Motor</b><i>Servo, bajo licencia MPL-2.0 (servo.org)</i></div>\
             <div class=\"row\"><b>Bloqueador</b><i>Propio, escrito en Rust</i></div>\
             <div class=\"row\"><b>Sandbox</b><i>{}</i></div>\
             <div class=\"row\"><b>Datos</b><i>Se guardan solo en este equipo</i></div>",
            env!("CARGO_PKG_VERSION"),
            sandbox_status()
        );
        self.open_internal(self.internal_page("Acerca de MercBave", &body));
    }

    fn handle_internal(&self, wv: &WebView, url: &Url) {
        let host = url.host_str().unwrap_or("");
        let mut parts = url.path().trim_start_matches('/').split('/');
        let (a, b) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
        match host {
            "set" => {
                let ok = self.settings.borrow_mut().apply(a, b);
                if ok {
                    let _ = self.settings.borrow().save(&data_dir().join("settings.json"));
                    self.apply_look();
                    wv.load(self.settings_page());
                }
            }
            "clear" => {
                match a {
                    "history" => {
                        let mut h = self.history.borrow_mut();
                        h.clear();
                        let _ = h.save(&data_dir().join("history.json"));
                    }
                    "bookmarks" => {
                        let mut bm = self.bookmarks.borrow_mut();
                        *bm = Bookmarks::default();
                        let _ = bm.save(&data_dir().join("bookmarks.json"));
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }

    fn apply_look(&self) {
        let css = look_css(&self.settings.borrow(), true);
        let js = format!("window.mb&&window.mb.look({})", serde_json::to_string(&css).unwrap());
        if self.chrome_ready.get() {
            if let Some(c) = self.chrome() {
                c.evaluate_javascript(js.clone(), |_| {});
            }
        }
        if self.menu_ready.get() {
            if let Some(m) = self.menu.borrow().as_ref() {
                m.evaluate_javascript(format!("window.mbm&&window.mbm.look({})", serde_json::to_string(&css).unwrap()), |_| {});
            }
        }
    }

    fn menu_rect(&self) -> (f32, f32, f32, f32) {
        let sc = self.scale();
        let w = self.window.inner_size().width as f32;
        (w - (MENU_W + 10.0) * sc, (CHROME_CSS_PX - 6.0) * sc, MENU_W * sc, MENU_H * sc)
    }

    fn menu_hit(&self, p: DevicePoint) -> Option<DevicePoint> {
        if !self.menu_open.get() {
            return None;
        }
        let (x, y, w, h) = self.menu_rect();
        (p.x >= x && p.x < x + w && p.y >= y && p.y < y + h).then(|| DevicePoint::new(p.x - x, p.y - y))
    }

    fn toggle_menu(&self) {
        if self.menu_open.get() {
            self.close_menu();
            return;
        }
        if self.menu.borrow().is_none() {
            let me = self.me.borrow().upgrade().expect("app state alive");
            let (_, _, w, h) = self.menu_rect();
            let ctx = Rc::new(self.window_ctx.offscreen_context(winit::dpi::PhysicalSize::new(w as u32, h as u32)));
            let wv = WebViewBuilder::new(&self.servo, ctx.clone())
                .url(data_url(MENU_HTML))
                .hidpi_scale_factor(Scale::new(self.scale()))
                .delegate(me)
                .build();
            self.menu_ctx.borrow_mut().replace(ctx);
            *self.menu.borrow_mut() = Some(wv);
        }
        if let Some(m) = self.menu.borrow().as_ref() {
            m.show();
        }
        self.menu_open.set(true);
        self.apply_look();
        self.menu_zoom();
        self.window.request_redraw();
    }

    fn close_menu(&self) {
        if !self.menu_open.get() {
            return;
        }
        self.menu_open.set(false);
        if let Some(m) = self.menu.borrow().as_ref() {
            m.hide();
        }
        self.window.request_redraw();
    }

    fn menu_zoom(&self) {
        if self.menu_ready.get() {
            if let Some(m) = self.menu.borrow().as_ref() {
                m.evaluate_javascript(format!("window.mbm&&window.mbm.set({})", self.zoom.get()), |_| {});
            }
        }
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
        self.open_internal(self.internal_page("Biblioteca", &body));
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
        self.open_internal(self.internal_page("Privacidad", &body));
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
        self.menu_zoom();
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
            icon: None,
            internal: false,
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
        let engine = self.settings.borrow().engine();
        let Some(resolved) = resolve_input(input, &engine) else { return };
        let target = resolved.url().clone();
        let target = match self.privacy.borrow_mut().check(&target, &target, ResourceKind::Document) {
            Decision::UpgradeToHttps(u) if self.settings.borrow().https => u,
            _ => target,
        };
        if target.scheme() == "file" {
            self.local_files.borrow_mut().insert(without_fragment(&target));
        }
        if let Some(wv) = self.active_webview() {
            self.user_nav.set(true);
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
            ("newtab", _) => { self.close_menu(); self.open_tab(None) }
            ("menu", _) => self.toggle_menu(),
            ("library", _) => { self.close_menu(); self.open_library() }
            ("privacy", _) => { self.close_menu(); self.open_privacy() }
            ("settings", _) => { self.close_menu(); self.open_settings() }
            ("about", _) => { self.close_menu(); self.open_about() }
            ("zoomin", _) => self.set_zoom(self.zoom.get() + 0.1),
            ("zoomout", _) => self.set_zoom(self.zoom.get() - 0.1),
            ("zoomreset", _) => self.set_zoom(1.0),
            ("fullscreen", _) => {
                self.close_menu();
                let on = self.window.fullscreen().is_none();
                self.window.set_fullscreen(on.then(|| winit::window::Fullscreen::Borderless(None)));
            }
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
        if self.menu_open.get() {
            if let (Some(m), Some(ctx)) = (self.menu.borrow().as_ref(), self.menu_ctx.borrow().as_ref()) {
                m.paint();
                let (x, y, mw, mh) = self.menu_rect();
                if let Some(blit) = ctx.render_to_parent_callback() {
                    blit(&gl, Rect::new(Point2D::new(x as i32, h - y as i32 - mh as i32), Size2D::new(mw as i32, mh as i32)));
                }
            }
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

    fn notify_favicon_changed(&self, wv: WebView) {
        let icon = favicon_uri(&wv);
        if self.with_tab(&wv, |t| t.icon = icon).is_some() {
            self.push_state();
        }
    }

    fn notify_url_changed(&self, wv: WebView, url: Url) {
        if self.with_tab(&wv, |t| { t.url = url.to_string(); t.internal = t.internal && url.scheme() == "data"; t.icon = None; }).is_some() {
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
                if self.is_menu(&wv) {
                    self.menu_ready.set(true);
                    self.apply_look();
                    self.menu_zoom();
                } else {
                    self.chrome_ready.set(true);
                    self.apply_look();
                    self.push_state();
                }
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
        if req.url.scheme() == "mercbave" {
            let trusted = self.tabs.borrow().iter().any(|t| t.webview.id() == wv.id() && t.internal);
            let url = req.url.clone();
            req.deny();
            if trusted {
                self.handle_internal(&wv, &url);
            }
            return;
        }
        // Una página web no puede llevar la pestaña a file:, data: ni esquemas raros.
        // Lo que escribe la persona en la barra de direcciones sí se respeta.
        let user = self.user_nav.replace(false);
        if !user {
            let from_web = wv.url().is_some_and(|u| matches!(u.scheme(), "http" | "https"));
            if from_web && !matches!(req.url.scheme(), "http" | "https" | "about") {
                req.deny();
                return;
            }
        }
        // HTTPS-by-default for links and redirects too.
        if req.url.scheme() == "http" && self.settings.borrow().https {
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
        // El proceso principal lee el disco por las páginas: solo lo que la
        // persona abrió, para que un proceso de contenido no pueda pedir otra cosa.
        if load.request().url.scheme() == "file" {
            let url = load.request().url.clone().into_url();
            let allowed = {
                let files = self.local_files.borrow();
                files.contains(&without_fragment(&url))
                    || wv.url().is_some_and(|page| files.contains(&without_fragment(&page)) && inside_folder_of(&page, &url))
            };
            if !allowed {
                load.intercept(WebResourceResponse::new(url)).cancel();
                return;
            }
        }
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
        let decision = if self.settings.borrow().blocker { self.privacy.borrow_mut().check(&url, &source, kind) } else { Decision::Allow };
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

        let servo = ServoBuilder::default()
            .opts(servo::Opts { multiprocess: MULTIPROCESS.load(std::sync::atomic::Ordering::Relaxed), ..Default::default() })
            .event_loop_waker(Box::new(waker.clone()))
            .build();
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
            settings: RefCell::new(Settings::load(&data_dir().join("settings.json")).unwrap_or_default()),
            menu: RefCell::new(None),
            menu_ctx: RefCell::new(None),
            menu_open: Cell::new(false),
            menu_ready: Cell::new(false),
            menu_hover: Cell::new(false),
            swallow_release: Cell::new(false),
            user_nav: Cell::new(false),
            history: RefCell::new(History::load(&data_dir().join("history.json")).unwrap_or_default()),
            bookmarks: RefCell::new(Bookmarks::load(&data_dir().join("bookmarks.json")).unwrap_or_default()),
            me: RefCell::new(Weak::new()),
            local_files: RefCell::new(Default::default()),
        });
        state.servo.set_delegate(Rc::new(NoLocalFiles));
        *state.me.borrow_mut() = Rc::downgrade(&state);

        let chrome = WebViewBuilder::new(&state.servo, state.chrome_ctx.clone())
            .url(data_url(CHROME_HTML))
            .hidpi_scale_factor(Scale::new(scale))
            .delegate(state.clone())
            .build();
        *state.chrome.borrow_mut() = Some(chrome);

        // HTTPS-by-default also applies to the first page.
        let first = start.take().map(|u| match state.privacy.borrow_mut().check(&u, &u, ResourceKind::Document) {
            Decision::UpgradeToHttps(s) if state.settings.borrow().https => s,
            _ => u,
        });
        if let Some(url) = first.as_ref().filter(|u| u.scheme() == "file") {
            state.local_files.borrow_mut().insert(without_fragment(url));
        }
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
                if let Some(l) = state.menu_hit(p) {
                    if let Some(m) = state.menu.borrow().as_ref() {
                        m.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(l.into())));
                    }
                    state.menu_hover.set(true);
                    return;
                } else if state.menu_hover.replace(false) {
                    if let Some(m) = state.menu.borrow().as_ref() {
                        m.notify_input_event(InputEvent::MouseMove(MouseMoveEvent::new(DevicePoint::new(-100.0, -100.0).into())));
                    }
                }
                let (chrome, local) = state.route(p);
                state.send_input(chrome, InputEvent::MouseMove(MouseMoveEvent::new(local.into())));
            }
            WindowEvent::MouseInput { state: st, button, .. } => {
                if st == ElementState::Released && state.swallow_release.replace(false) {
                    return;
                }
                if state.menu_open.get() {
                    let action = if st == ElementState::Pressed { MouseButtonAction::Down } else { MouseButtonAction::Up };
                    if let Some(l) = state.menu_hit(state.cursor.get()) {
                        if let Some(m) = state.menu.borrow().as_ref() {
                            m.notify_input_event(InputEvent::MouseButton(MouseButtonEvent::new(action, MouseButton::Primary, l.into())));
                        }
                    } else if st == ElementState::Pressed {
                        state.close_menu();
                        state.swallow_release.set(true);
                    }
                    return;
                }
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
                if state.menu_hit(state.cursor.get()).is_some() {
                    return;
                }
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
                if pressed && state.menu_open.get() && event.logical_key == WKey::Named(WNamed::Escape) {
                    state.close_menu();
                    return;
                }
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

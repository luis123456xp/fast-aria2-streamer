use crate::{
    adguard::AdGuard,
    config::{Level, Page, Profile, Settings, display_url, now, web_url},
    engine::{Engine, Session},
    logs::Log,
    media::Source,
    native,
    webview_stream::TOKEN_PARAMETER,
};
use anyhow::{Context, Result, bail, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashSet, VecDeque},
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, Rect, Webview, WebviewUrl,
    webview::{NewWindowResponse, WebviewBuilder},
};
use tokio::io::AsyncWriteExt;
use url::Url;
use uuid::Uuid;

const MAX_TABS: usize = 16;
pub const WINDOW: &str = "desktop";
pub const CHROME: &str = "chrome";
const ADAPTER: &str = include_str!("video_adapter.js");
const HLS_ADAPTER: &str = include_str!("hls_adapter.js");

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Tab {
    pub id: String,
    pub url: String,
    pub title: String,
    pub back: bool,
    pub forward: bool,
    pub loading: bool,
    pub media: &'static str,
    #[serde(skip)]
    revision: u64,
    #[serde(skip)]
    seen: HashSet<String>,
    #[serde(skip)]
    redirects: VecDeque<(Url, Url)>,
    #[serde(skip)]
    activation: u64,
    #[serde(skip)]
    claimed_media: Option<Url>,
    #[serde(skip)]
    route: Option<NativeRoute>,
}

#[derive(Clone)]
struct NativeRoute {
    url: String,
    session: Arc<Session>,
}

impl Tab {
    fn new() -> Self {
        Self {
            id: format!("site-{}", Uuid::new_v4().simple()),
            url: "about:blank".into(),
            title: "Nueva pestaña".into(),
            back: false,
            forward: false,
            loading: false,
            media: "idle",
            revision: 0,
            seen: HashSet::new(),
            redirects: VecDeque::new(),
            activation: 0,
            claimed_media: None,
            route: None,
        }
    }
    fn owner(&self) -> String {
        format!("{}:{}", self.id, self.revision)
    }
}

#[derive(Clone, Copy, Deserialize)]
pub struct Layout {
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    hidden: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            x: 0.,
            y: 94.,
            width: 1024.,
            height: 630.,
            hidden: true,
        }
    }
}

#[derive(Default)]
struct Browser {
    tabs: Vec<Tab>,
    active: String,
    region: Layout,
    fullscreen: bool,
    downloads: Vec<Download>,
    address_focus: u64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Download {
    pub id: String,
    pub file: String,
    pub bytes: u64,
    pub total: u64,
    pub state: &'static str,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub settings: Settings,
    pub adguard: &'static str,
    pub tabs: Vec<Tab>,
    pub active: String,
    pub fullscreen: bool,
    pub history: Vec<Page>,
    pub favorites: Vec<Page>,
    pub downloads: Vec<Download>,
    pub transfers: Vec<crate::engine::Transfer>,
    pub cache_bytes: u64,
    pub logs: Vec<crate::logs::Event>,
    pub address_focus: u64,
    pub hls: Option<HlsStatus>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HlsStatus {
    enabled: bool,
    compatible: bool,
    attempted: bool,
    hits: u64,
    cached_bytes: u64,
    connections: u32,
    buffer_seconds: f64,
    #[serde(default)]
    download: Option<HlsDownload>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HlsDownload {
    state: String,
    completed: u64,
    total: u64,
    message: String,
}

pub struct Desktop {
    pub engine: Arc<Engine>,
    pub adguard: AdGuard,
    pub log: Log,
    profile_path: PathBuf,
    browser_path: PathBuf,
    profile: Mutex<Profile>,
    browser: Mutex<Browser>,
    dirty: AtomicBool,
    pub closing: AtomicBool,
    pub transitions: tokio::sync::Mutex<()>,
    writing: tokio::sync::Mutex<()>,
}

impl Desktop {
    pub fn new(
        profile: Profile,
        profile_path: PathBuf,
        browser_path: PathBuf,
        adguard: AdGuard,
        engine: Arc<Engine>,
    ) -> Arc<Self> {
        Arc::new(Self {
            log: engine.log.clone(),
            engine,
            adguard,
            profile_path,
            browser_path,
            profile: Mutex::new(profile),
            browser: Mutex::default(),
            dirty: AtomicBool::new(false),
            closing: AtomicBool::new(false),
            transitions: tokio::sync::Mutex::new(()),
            writing: tokio::sync::Mutex::new(()),
        })
    }

    pub fn settings(&self) -> Settings {
        self.profile.lock().unwrap().settings.clone()
    }

    pub fn apply_settings(&self, settings: Settings) {
        self.log.set_level(settings.log_level);
        self.profile.lock().unwrap().settings = settings;
        self.dirty.store(true, Ordering::Release);
    }

    pub async fn snapshot(&self) -> Snapshot {
        let (transfers, cache_bytes) = self.engine.snapshot().await;
        let browser = self.browser.lock().unwrap();
        let profile = self.profile.lock().unwrap();
        Snapshot {
            settings: profile.settings.clone(),
            adguard: self.adguard.status(),
            tabs: browser.tabs.clone(),
            active: browser.active.clone(),
            fullscreen: browser.fullscreen,
            history: profile.history.clone(),
            favorites: profile.favorites.clone(),
            downloads: browser.downloads.clone(),
            transfers,
            cache_bytes,
            logs: self.log.snapshot(),
            address_focus: browser.address_focus,
            hls: None,
        }
    }

    pub fn page_allowed(&self, url: &Url) -> bool {
        if url.as_str() == "about:blank" {
            return true;
        }
        web_url(url.as_str()).is_ok()
            && url.origin().ascii_serialization() != format!("http://{}", self.engine.address)
            && !(cfg!(debug_assertions)
                && url.origin().ascii_serialization() == "http://127.0.0.1:1420")
    }

    pub fn add(self: &Arc<Self>, app: &AppHandle, url: Url, activate: bool) -> Result<String> {
        ensure!(self.page_allowed(&url), "Dirección fuera del navegador.");
        let window = app.get_window(WINDOW).context("Ventana cerrada.")?;
        let tab = Tab::new();
        let id = tab.id.clone();
        {
            let mut browser = self.browser.lock().unwrap();
            ensure!(
                browser.tabs.len() < MAX_TABS,
                "Ya hay {MAX_TABS} pestañas abiertas."
            );
            browser.tabs.push(tab);
        }
        let state = self.clone();
        let navigating = id.clone();
        let popup = self.clone();
        let popup_app = app.clone();
        let builder = WebviewBuilder::new(&id, WebviewUrl::External(Url::parse("about:blank")?))
            .data_directory(self.browser_path.clone())
            .devtools(false)
            .browser_extensions_enabled(true)
            .initialization_script(ADAPTER)
            .initialization_script_for_all_frames(hls_adapter())
            .on_navigation(move |url| {
                if !state.page_allowed(url) {
                    return false;
                }
                state.navigation_started(&navigating, url);
                true
            })
            .on_new_window(move |url, _| {
                if popup.settings().block_popups || !popup.page_allowed(&url) {
                    popup
                        .log
                        .push(Level::Debug, "Se bloqueó una ventana emergente.");
                } else {
                    let state = popup.clone();
                    let app = popup_app.clone();
                    tauri::async_runtime::spawn(async move {
                        let _operation = state.transitions.lock().await;
                        if state.add(&app, url, true).is_err() {
                            state
                                .log
                                .push(Level::Warn, "No se pudo abrir la pestaña emergente.");
                        }
                    });
                }
                NewWindowResponse::Deny
            });

        #[cfg(debug_assertions)]
        let builder = debug_browser_port(builder, "FAST_ARIA2_TEST_SITE_PORT");
        let view = match window.add_child(
            builder,
            LogicalPosition::new(0., 0.),
            LogicalSize::new(1., 1.),
        ) {
            Ok(view) => view,
            Err(error) => {
                self.browser.lock().unwrap().tabs.retain(|tab| tab.id != id);
                return Err(error.into());
            }
        };
        view.hide()?;
        native::attach(&view, self.clone())?;
        AdGuard::initialize(self, &view);
        if url.as_str() != "about:blank" {
            view.navigate(url)?;
        }
        if activate {
            self.activate(app, &id)?
        }
        Ok(id)
    }

    pub fn restore_tabs(self: &Arc<Self>, app: &AppHandle) -> Result<()> {
        let profile = self.profile.lock().unwrap().clone();
        let mut restored = Vec::new();
        for tab in profile.tabs.iter().take(MAX_TABS) {
            let url = web_url(tab).unwrap_or_else(|_| Url::parse("about:blank").unwrap());
            if self.page_allowed(&url) {
                restored.push(self.add(app, url, false)?);
            }
        }
        if restored.is_empty() {
            let home = Url::parse(&self.settings().home)?;
            let url = if self.page_allowed(&home) {
                home
            } else {
                Url::parse("about:blank")?
            };
            self.add(app, url, true)?;
        } else {
            self.activate(app, &restored[profile.active_index.min(restored.len() - 1)])?;
        }
        Ok(())
    }

    pub fn activate(&self, app: &AppHandle, id: &str) -> Result<()> {
        {
            let mut browser = self.browser.lock().unwrap();
            ensure!(
                browser.tabs.iter().any(|tab| tab.id == id),
                "La pestaña se cerró."
            );
            browser.active = id.to_owned();
        }
        self.dirty.store(true, Ordering::Release);
        self.render(app)
    }

    pub fn close_tab(self: &Arc<Self>, app: &AppHandle, id: &str) -> Result<()> {
        let (tab, next, active) = {
            let mut browser = self.browser.lock().unwrap();
            let position = browser
                .tabs
                .iter()
                .position(|tab| tab.id == id)
                .context("La pestaña se cerró.")?;
            let tab = browser.tabs.remove(position);
            let next = browser
                .tabs
                .get(position)
                .or_else(|| browser.tabs.last())
                .map(|tab| tab.id.clone());
            (tab, next, browser.active == id)
        };
        self.release_owner(tab.owner());
        if let Some(view) = app.get_webview(id) {
            view.close()?;
        }
        if active {
            if let Some(next) = next {
                self.activate(app, &next)?;
            } else {
                self.add(app, Url::parse("about:blank")?, true)?;
            }
        }
        self.dirty.store(true, Ordering::Release);
        Ok(())
    }

    pub fn active_view(&self, app: &AppHandle) -> Result<Webview> {
        app.get_webview(&self.browser.lock().unwrap().active)
            .context("No hay una pestaña activa.")
    }

    pub fn navigate(&self, app: &AppHandle, value: &str) -> Result<()> {
        let address = value.trim();
        let url = if address == "about:blank" {
            Url::parse(address)?
        } else if address.starts_with("http://") || address.starts_with("https://") {
            web_url(address)?
        } else if !address.contains(char::is_whitespace)
            && (address.contains('.')
                || address.starts_with("localhost")
                || address.starts_with('['))
            && !address.contains("://")
        {
            web_url(&format!("https://{address}"))?
        } else {
            bail!("Introduce una dirección HTTPS o HTTP.");
        };
        ensure!(self.page_allowed(&url), "Dirección fuera del navegador.");
        self.active_view(app)?.navigate(url)?;
        Ok(())
    }

    pub fn set_layout(&self, app: &AppHandle, layout: Layout) -> Result<()> {
        ensure!(
            [layout.x, layout.y, layout.width, layout.height]
                .iter()
                .all(|value| value.is_finite() && (0. ..=32000.).contains(value)),
            "Área inválida."
        );
        self.browser.lock().unwrap().region = layout;
        self.render(app)
    }

    fn render(&self, app: &AppHandle) -> Result<()> {
        let (show, hide, region, fullscreen) = {
            let browser = self.browser.lock().unwrap();
            let mut show = None;
            let mut hide = Vec::new();
            for tab in &browser.tabs {
                if tab.id == browser.active
                    && tab.url != "about:blank"
                    && (!browser.region.hidden || browser.fullscreen)
                {
                    show = Some(tab.id.clone());
                } else {
                    hide.push(tab.id.clone());
                }
            }
            (show, hide, browser.region, browser.fullscreen)
        };
        for tab in hide {
            if let Some(view) = app.get_webview(&tab) {
                view.hide()?;
            }
        }
        if let Some(view) = show.as_deref().and_then(|tab| app.get_webview(tab)) {
            let window = view.window();
            let actual: LogicalSize<f64> = window.inner_size()?.to_logical(window.scale_factor()?);
            let (x, y, width, height) = if fullscreen {
                (0., 0., actual.width, actual.height)
            } else {
                (
                    region.x,
                    region.y,
                    region.width.min((actual.width - region.x).max(0.)),
                    region.height.min((actual.height - region.y).max(0.)),
                )
            };
            view.set_bounds(Rect {
                position: LogicalPosition::new(x, y).into(),
                size: LogicalSize::new(width.max(1.), height.max(1.)).into(),
            })?;
            view.show()?;
        }
        Ok(())
    }

    pub fn fullscreen(&self, app: &AppHandle, requested: Option<bool>) -> Result<()> {
        let window = app.get_window(WINDOW).context("Ventana cerrada.")?;
        let previous = self.browser.lock().unwrap().fullscreen;
        let next = requested.unwrap_or(!previous);
        if next == previous {
            return Ok(());
        }
        window.set_fullscreen(next)?;
        self.browser.lock().unwrap().fullscreen = next;
        self.render(app)
    }

    pub fn focus_address(&self, app: &AppHandle) {
        self.browser.lock().unwrap().address_focus += 1;
        if let Some(chrome) = app.get_webview(CHROME) {
            let _ = chrome.set_focus();
        }
    }

    fn release_owner(&self, owner: String) {
        let engine = self.engine.clone();
        tauri::async_runtime::spawn(async move {
            engine.release_owner(&owner).await;
        });
    }

    fn navigation_started(&self, id: &str, url: &Url) {
        let old = {
            let mut browser = self.browser.lock().unwrap();
            let Some(tab) = browser.tabs.iter_mut().find(|tab| tab.id == id) else {
                return;
            };
            let previous = tab.owner();
            tab.revision += 1;
            tab.seen.clear();
            tab.redirects.clear();
            tab.claimed_media = None;
            tab.route = None;
            tab.media = "idle";
            tab.loading = url.as_str() != "about:blank";
            previous
        };
        self.release_owner(old);
    }

    pub fn page_changed(
        &self,
        app: &AppHandle,
        id: &str,
        url: Url,
        title: String,
        command_status: (bool, bool),
        finished: bool,
    ) {
        if !self.page_allowed(&url) {
            return;
        }
        let title = title.chars().take(160).collect::<String>();
        {
            let mut browser = self.browser.lock().unwrap();
            let Some(tab) = browser.tabs.iter_mut().find(|tab| tab.id == id) else {
                return;
            };
            tab.url = url.to_string();
            tab.title = if url.as_str() == "about:blank" {
                "Nueva pestaña".into()
            } else {
                title.clone()
            };
            (tab.back, tab.forward) = command_status;
            if finished {
                tab.loading = false;
            }
        }
        if url.as_str() != "about:blank" {
            self.profile.lock().unwrap().visit(&url, &title);
        }
        if finished
            && invidious_watch(&url)
            && self.settings().enabled
            && let Some(view) = app.get_webview(id)
        {
            let _ = view.eval(format!(
                "window.__fastAriaVideo?.offerProgressive({})",
                js(url.as_str()),
            ));
        }
        if finished && let Some(view) = app.get_webview(id) {
            self.configure_hls(&view, &url);
        }
        self.dirty.store(true, Ordering::Release);
        let _ = self.render(app);
    }

    pub fn toggle_favorite(&self) -> Result<()> {
        let (url, title) = {
            let browser = self.browser.lock().unwrap();
            let current = browser
                .tabs
                .iter()
                .find(|tab| tab.id == browser.active)
                .context("No hay una pestaña activa.")?;
            (display_url(&web_url(&current.url)?), current.title.clone())
        };
        let mut profile = self.profile.lock().unwrap();
        if let Some(index) = profile.favorites.iter().position(|page| page.url == url) {
            profile.favorites.remove(index);
        } else {
            profile.favorites.insert(
                0,
                Page {
                    url,
                    title,
                    visited: now(),
                },
            );
            profile.favorites.truncate(400);
        }
        self.dirty.store(true, Ordering::Release);
        Ok(())
    }

    pub fn clear_history(&self) {
        self.profile.lock().unwrap().history.clear();
        self.dirty.store(true, Ordering::Release);
    }

    pub fn add_download(&self, download: Download) {
        let mut browser = self.browser.lock().unwrap();
        if let Some(current) = browser
            .downloads
            .iter_mut()
            .find(|row| row.id == download.id)
        {
            *current = download;
        } else {
            browser.downloads.insert(0, download);
            browser.downloads.truncate(100);
        }
    }

    pub async fn save(&self) -> Result<()> {
        let _guard = self.writing.lock().await;
        if !self.dirty.swap(false, Ordering::AcqRel) {
            return Ok(());
        }
        let serialized = {
            let browser = self.browser.lock().unwrap();
            let mut profile = self.profile.lock().unwrap().clone();
            profile.tabs = browser
                .tabs
                .iter()
                .map(|tab| {
                    web_url(&tab.url)
                        .map(|url| display_url(&url))
                        .unwrap_or_else(|_| "about:blank".into())
                })
                .collect();
            profile.active_index = browser
                .tabs
                .iter()
                .position(|tab| tab.id == browser.active)
                .unwrap_or_default();
            profile
        };
        if let Err(error) = serialized.save(&self.profile_path).await {
            self.dirty.store(true, Ordering::Release);
            return Err(error);
        }
        Ok(())
    }

    pub fn redirected(&self, label: &str, mut from: Url, mut to: Url) {
        if !self.page_allowed(&from) || !self.page_allowed(&to) || from == to {
            return;
        }
        if from.query_pairs().any(|(key, _)| key == TOKEN_PARAMETER) {
            return;
        }
        from.set_fragment(None);
        to.set_fragment(None);
        let mut browser = self.browser.lock().unwrap();
        let Some(tab) = browser.tabs.iter_mut().find(|tab| tab.id == label) else {
            return;
        };
        tab.redirects.retain(|(old, _)| *old != from);
        tab.redirects.push_front((from, to));
        tab.redirects.truncate(64);
    }

    pub fn native_session(&self, label: &str, address: &str) -> Option<Arc<Session>> {
        let browser = self.browser.lock().unwrap();
        let route = browser
            .tabs
            .iter()
            .find(|tab| tab.id == label)?
            .route
            .as_ref()?;
        (route.url == address && !route.session.cancel.is_cancelled() && route.session.is_valid())
            .then(|| route.session.clone())
    }

    fn begin_media(&self, owner: &str, original: &Url) -> Option<u64> {
        let mut browser = self.browser.lock().unwrap();
        let tab = browser.tabs.iter_mut().find(|tab| tab.owner() == owner)?;
        if tab.claimed_media.as_ref() == Some(original) {
            return None;
        }
        tab.claimed_media = Some(original.clone());
        tab.activation += 1;
        tab.media = "preparing";
        if let Some(previous) = tab.route.take() {
            let engine = self.engine.clone();
            tauri::async_runtime::spawn(async move {
                engine.release(&previous.session.token).await;
            });
        }
        Some(tab.activation)
    }

    fn current_media(&self, owner: &str, activation: u64) -> bool {
        self.settings().enabled
            && self
                .browser
                .lock()
                .unwrap()
                .tabs
                .iter()
                .any(|tab| tab.owner() == owner && tab.activation == activation)
    }

    fn update_media(&self, owner: &str, activation: u64, media: &'static str) -> bool {
        let mut browser = self.browser.lock().unwrap();
        let Some(tab) = browser
            .tabs
            .iter_mut()
            .find(|tab| tab.owner() == owner && tab.activation == activation)
        else {
            return false;
        };
        tab.media = media;
        if media == "fallback" {
            tab.claimed_media = None;
            tab.route = None;
        }
        true
    }

    pub fn detected(self: &Arc<Self>, view: &Webview, document: Url, source: Source) {
        let settings = self.settings();
        if !settings.enabled
            || !self.page_allowed(&source.url)
            || !self.page_allowed(&document)
            || source
                .url
                .query_pairs()
                .any(|(name, _)| name == TOKEN_PARAMETER)
        {
            return;
        }
        let (owner, aliases) = {
            let mut browser = self.browser.lock().unwrap();
            let Some(tab) = browser.tabs.iter_mut().find(|tab| tab.id == view.label()) else {
                return;
            };
            if tab.seen.len() >= 48 || !tab.seen.insert(source.url.to_string()) {
                return;
            }
            let mut aliases = vec![source.url.clone()];
            // A site's chosen media URL can redirect to a signed delivery URL. Only
            // associate endpoints that WebView2 observed within this tab's navigation.
            for _ in 0..8 {
                let count = aliases.len();
                for (earlier, later) in &tab.redirects {
                    if aliases.contains(later) && !aliases.contains(earlier) {
                        aliases.push(earlier.clone());
                    }
                }
                if aliases.len() == count {
                    break;
                }
            }
            (tab.owner(), aliases)
        };
        let state = self.clone();
        let view = view.clone();
        tauri::async_runtime::spawn(async move {
            let origin = document.origin().ascii_serialization();
            let listed = serde_json::to_string(&aliases).unwrap_or_default();
            let selector = format!(
                "window.__fastAriaVideo?.candidate({listed},{})",
                js(&origin)
            );
            let mut selected = None;
            for _ in 0..3 {
                if let Some(value) = eval(&view, selector.clone()).await
                    && let Ok(value) = serde_json::from_str::<Url>(&value)
                    && aliases.contains(&value)
                {
                    selected = Some(value);
                    break;
                }
                tokio::time::sleep(Duration::from_millis(180)).await;
            }
            let Some(selected) = selected else { return };
            let Some(activation) = state.begin_media(&owner, &selected) else {
                return;
            };
            let progressive = invidious_watch(&document);
            let original = selected.clone();
            if !state
                .attach_player(
                    &view, &owner, activation, origin, selected, source, settings,
                )
                .await
                && state.update_media(&owner, activation, "fallback")
            {
                if progressive {
                    let _ = view.eval(format!(
                        "window.__fastAriaVideo?.fallbackProgressive({})",
                        js(original.as_str()),
                    ));
                }
                state
                    .log
                    .push(Level::Debug, "Se mantuvo la reproducción del sitio.");
            }
        });
    }

    async fn attach_player(
        &self,
        view: &Webview,
        owner: &str,
        activation: u64,
        origin: String,
        original: Url,
        source: Source,
        settings: Settings,
    ) -> bool {
        let Ok(session) = self
            .engine
            .register(owner.to_owned(), origin.clone(), source, settings)
            .await
        else {
            self.log.push(
                Level::Debug,
                "El origen no confirmó un rango de video autorizado.",
            );
            return false;
        };
        let mut playback = original.clone();
        playback
            .query_pairs_mut()
            .append_pair(TOKEN_PARAMETER, &session.token);
        let playback = playback.to_string();
        let prepared = self.current_media(owner, activation)
            && self.engine.prime(&session).await.is_ok()
            && self.current_media(owner, activation);
        let route_bound = if prepared {
            let mut browser = self.browser.lock().unwrap();
            if let Some(tab) = browser
                .tabs
                .iter_mut()
                .find(|tab| tab.owner() == owner && tab.activation == activation)
            {
                tab.route = Some(NativeRoute {
                    url: playback.clone(),
                    session: session.clone(),
                });
                true
            } else {
                false
            }
        } else {
            false
        };
        if route_bound {
            let call = format!(
                "window.__fastAriaVideo?.apply({},{},{})",
                js(original.as_str()),
                js(&playback),
                js(&origin)
            );
            if eval(view, call).await.as_deref() == Some("true") {
                loop {
                    tokio::select! {
                        _ = session.cancel.cancelled() => return true,
                        _ = tokio::time::sleep(Duration::from_millis(750)) => (),
                    }
                    let progress = self.engine.cache_progress(&session).await;
                    let wanted = format!(
                        "window.__fastAriaVideo?.status({},{progress})",
                        js(&playback)
                    );
                    match eval(view, wanted).await.as_deref() {
                        Some("\"active\"") => {
                            self.update_media(owner, activation, "active");
                        }
                        Some("\"pending\"") => (),
                        _ => break,
                    }
                }
            }
        }
        self.engine.release(&session.token).await;
        false
    }

    pub async fn cancel_transfer(&self, app: &AppHandle, id: &str) {
        if let Some(session) = self.engine.session_by_id(id).await {
            let bound = {
                let browser = self.browser.lock().unwrap();
                browser
                    .tabs
                    .iter()
                    .find(|tab| tab.owner() == session.owner)
                    .map(|tab| {
                        (
                            tab.id.clone(),
                            tab.activation,
                            tab.route
                                .as_ref()
                                .filter(|route| route.session.token == session.token)
                                .map(|route| route.url.clone()),
                        )
                    })
            };
            if let Some((tab, activation, address)) = bound {
                if let Some(address) = address
                    && let Some(view) = app.get_webview(&tab)
                {
                    let _ = eval(
                        &view,
                        format!("window.__fastAriaVideo?.restore({})", js(&address)),
                    )
                    .await;
                }
                self.update_media(&session.owner, activation, "fallback");
            }
            self.engine.release(&session.token).await;
        }
    }

    pub async fn reset_media(&self, app: &AppHandle, reload: bool) {
        let tabs = {
            let mut browser = self.browser.lock().unwrap();
            let before = browser.tabs.clone();
            for tab in &mut browser.tabs {
                tab.revision += 1;
                tab.media = "idle";
                tab.seen.clear();
                tab.redirects.clear();
                tab.claimed_media = None;
                tab.route = None;
            }
            before
        };
        for tab in tabs {
            if let Some(view) = app.get_webview(&tab.id) {
                if reload && tab.url != "about:blank" {
                    let _ = view.reload();
                } else {
                    let _ = view.eval(
                        "window.__fastAriaVideo?.restore(); window.__fastAriaVideo?.removeOffer()",
                    );
                    if let Ok(url) = Url::parse(&tab.url) {
                        self.configure_hls(&view, &url);
                    }
                }
            }
            self.engine.release_owner(&tab.owner()).await;
        }
    }

    pub async fn hls_status(&self, app: &AppHandle, snapshot: &Snapshot) -> Option<HlsStatus> {
        let tab = snapshot.tabs.iter().find(|tab| tab.id == snapshot.active)?;
        let page = Url::parse(&tab.url).ok()?;
        Self::hls_provider(&page)?;
        let site = app.get_webview(&tab.id)?;
        // Some pages keep loading long after the player starts. Configure on
        // polling too, rather than waiting solely for NavigationCompleted.
        self.configure_hls(&site, &page);
        let code = format!("window.__fastAriaHlsStatus?.({}) ?? null", js(&tab.url));
        serde_json::from_str(&eval(&site, code).await?).ok()
    }

    pub fn hls_download(self: &Arc<Self>, app: &AppHandle, cancel: bool) -> Result<()> {
        let snapshot = self.browser.lock().unwrap();
        let tab = snapshot
            .tabs
            .iter()
            .find(|tab| tab.id == snapshot.active)
            .context("No hay una pestaña activa.")?;
        let url = Url::parse(&tab.url)?;
        ensure!(
            Self::hls_provider(&url).is_some(),
            "Esta página no admite descargas HLS."
        );
        let view = app
            .get_webview(&tab.id)
            .context("No se encontró la pestaña.")?;
        let page = tab.url.clone();
        if cancel {
            view.eval(format!(
                "window.__fastAriaHlsDownload?.({}, true)",
                js(&page)
            ))?;
            return Ok(());
        }
        let id = format!("hls-{}", Uuid::new_v4().simple());
        let title: String = tab
            .title
            .chars()
            .filter(|c| !c.is_control() && !"<>:\"/\\|?*".contains(*c))
            .take(90)
            .collect();
        let file = format!(
            "{}-{}.ts",
            if title.trim().is_empty() {
                "video"
            } else {
                title.trim().trim_end_matches('.')
            },
            &id[4..12]
        );
        let directory = app
            .path()
            .download_dir()
            .context("No se encontró la carpeta de descargas.")?;
        let final_path = directory.join(&file);
        let temporary = directory.join(format!(".fast-aria-{id}.part"));
        view.eval(format!(
            "window.__fastAriaHlsDownload?.({}, false, {})",
            js(&page),
            js(&id)
        ))?;
        let state = self.clone();
        tauri::async_runtime::spawn(async move {
            let row = |bytes, status| Download {
                id: id.clone(),
                file: file.clone(),
                bytes,
                total: 0,
                state: status,
            };
            state.add_download(row(0, "active"));
            let mut bytes = 0u64;
            let result: Result<()> = async {
                let mut output = tokio::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&temporary)
                    .await?;
                let mut idle = tokio::time::Instant::now();
                loop {
                    let code = format!(
                        "window.__fastAriaHlsTake?.({}, {}) ?? null",
                        js(&page),
                        js(&id)
                    );
                    let raw = eval(&view, code)
                        .await
                        .context("La pestaña dejó de responder.")?;
                    let value: serde_json::Value = serde_json::from_str(&raw)?;
                    if let Some(error) = value.get("error").and_then(|v| v.as_str()) {
                        bail!("{error}");
                    }
                    if let Some(end) = value.get("end").and_then(|v| v.as_str()) {
                        ensure!(end == "ok" && bytes > 0, "{end}");
                        break;
                    }
                    if let Some(data) = value.get("data").and_then(|v| v.as_str()) {
                        let chunk = STANDARD.decode(data)?;
                        ensure!(
                            !chunk.is_empty() && chunk.len() <= 128 * 1024,
                            "Bloque de descarga inválido."
                        );
                        output.write_all(&chunk).await?;
                        bytes = bytes
                            .checked_add(chunk.len() as u64)
                            .context("Archivo demasiado grande.")?;
                        state.add_download(row(bytes, "active"));
                        idle = tokio::time::Instant::now();
                    } else {
                        ensure!(
                            idle.elapsed() < Duration::from_secs(90),
                            "La descarga dejó de responder."
                        );
                        tokio::time::sleep(Duration::from_millis(50)).await;
                    }
                }
                output.flush().await?;
                drop(output);
                ensure!(
                    !tokio::fs::try_exists(&final_path).await?,
                    "El archivo ya existe."
                );
                tokio::fs::rename(&temporary, &final_path).await?;
                Ok(())
            }
            .await;
            if let Err(error) = result {
                let _ = view.eval(format!(
                    "window.__fastAriaHlsDownload?.({}, true)",
                    js(&page)
                ));
                let _ = tokio::fs::remove_file(&temporary).await;
                eprintln!("No se pudo guardar el video: {error}");
                state.log.push(Level::Warn, "No se pudo guardar el video.");
                state.add_download(row(bytes, "interrupted"));
            } else {
                state.add_download(row(bytes, "complete"));
            }
        });
        Ok(())
    }

    fn hls_provider(url: &Url) -> Option<String> {
        if url.scheme() == "https"
            && url.host_str() == Some("tube.perverzija.com")
            && url.port().is_none()
        {
            Some("https://pervl10.xtremestream.xyz".to_owned())
        } else {
            hls_fixture_provider(url)
        }
    }

    fn configure_hls(&self, view: &Webview, url: &Url) {
        let Some(provider) = Self::hls_provider(url) else {
            return;
        };
        let settings = self.settings();
        let concurrency = if settings.enabled && settings.speed_kib == 0 {
            settings.connections
        } else {
            0
        };
        let memory = settings.buffer_mib.clamp(4, 32) * 1024 * 1024;
        let _ = view.eval(format!(
            "window.__fastAriaHlsConfigure?.({},{},{concurrency},{memory})",
            js(url.as_str()),
            js(&provider),
        ));
    }
}

#[cfg(debug_assertions)]
fn hls_fixture() -> Option<(String, String)> {
    let port = |variable| std::env::var(variable).ok()?.parse::<u16>().ok();
    Some((
        format!("http://127.0.0.1:{}", port("FAST_ARIA2_HLS_FIXTURE_HOST")?),
        format!(
            "http://127.0.0.1:{}",
            port("FAST_ARIA2_HLS_FIXTURE_PROVIDER")?
        ),
    ))
}

fn hls_fixture_provider(_url: &Url) -> Option<String> {
    #[cfg(debug_assertions)]
    if let Some((host, provider)) = hls_fixture()
        && _url.origin().ascii_serialization() == host
        && _url.path() == "/hls-test"
    {
        return Some(provider);
    }
    None
}

fn hls_adapter() -> String {
    let script = HLS_ADAPTER.to_owned();
    #[cfg(debug_assertions)]
    {
        let mut script = script;
        if let Some((host, provider)) = hls_fixture() {
            script = script.replace(
                "/* fixture */ null",
                &serde_json::json!({ "host": host, "provider": provider }).to_string(),
            );
        }
        if std::env::var_os("FAST_ARIA2_HLS_TRACE").is_some() {
            script = script.replace("/* trace */ false", "true");
        }
        return script;
    }
    #[cfg(not(debug_assertions))]
    script
}

#[cfg(debug_assertions)]
pub fn debug_browser_port(
    builder: WebviewBuilder<tauri::Wry>,
    variable: &str,
) -> WebviewBuilder<tauri::Wry> {
    match std::env::var(variable)
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .filter(|port| *port >= 1024)
    {
        Some(port) => builder.additional_browser_args(&format!(
            "--remote-debugging-port={port} --remote-debugging-address=127.0.0.1"
        )),
        None => builder,
    }
}

fn invidious_watch(url: &Url) -> bool {
    if url.path() != "/watch" {
        return false;
    }
    if url.scheme() == "https"
        && url.host_str() == Some("yt.chocolatemoo53.com")
        && url.port().is_none()
    {
        return true;
    }
    #[cfg(debug_assertions)]
    if url.scheme() == "http"
        && url.host_str() == Some("127.0.0.1")
        && url.port()
            == std::env::var("FAST_ARIA2_INVIDIOUS_FIXTURE_PORT")
                .ok()
                .and_then(|value| value.parse().ok())
        && url.port().is_some()
    {
        return true;
    }
    false
}

fn js(value: &str) -> String {
    serde_json::to_string(value).unwrap_or_default()
}

async fn eval(view: &Webview, code: String) -> Option<String> {
    let (send, receive) = tokio::sync::oneshot::channel();
    let send = Mutex::new(Some(send));
    view.eval_with_callback(code, move |value| {
        if let Some(send) = send.lock().unwrap().take() {
            let _ = send.send(value);
        }
    })
    .ok()?;
    tokio::time::timeout(Duration::from_secs(2), receive)
        .await
        .ok()?
        .ok()
}

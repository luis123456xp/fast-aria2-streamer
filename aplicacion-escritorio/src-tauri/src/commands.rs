use crate::{
    adguard::AdGuard,
    browser::{CHROME, Desktop, Layout, Snapshot, WINDOW},
    config::{Level, Profile, Settings},
    engine::{Engine, packaged_aria},
    logs::Log,
    native,
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use std::{
    path::PathBuf,
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use tauri::{
    AppHandle, LogicalPosition, LogicalSize, Manager, State, Webview, WebviewUrl, WindowBuilder,
    WindowEvent,
    webview::{NewWindowResponse, WebviewBuilder},
};
use tauri_plugin_dialog::DialogExt;
use url::Url;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
enum Action {
    NewTab,
    CloseTab { id: String },
    SelectTab { id: String },
    Navigate { url: String },
    Back,
    Forward,
    Reload,
    Stop,
    Home,
    Fullscreen,
    Favorite,
    ClearHistory,
    ClearCache,
    CancelTransfer { id: String },
    CancelDownload { id: String },
    DownloadHls,
    CancelHlsDownload,
}

type Reply<T> = std::result::Result<T, String>;

fn authorize(view: &Webview) -> Result<()> {
    ensure!(view.label() == CHROME, "Acceso reservado a la interfaz.");
    ensure!(ui_url(&view.url()?), "Origen no autorizado.");
    Ok(())
}

fn ui_url(url: &Url) -> bool {
    matches!(
        url.origin().ascii_serialization().as_str(),
        "http://tauri.localhost" | "https://tauri.localhost"
    ) || url.scheme() == "tauri" && url.host_str() == Some("localhost")
        || cfg!(debug_assertions) && url.origin().ascii_serialization() == "http://127.0.0.1:1420"
}

#[tauri::command]
async fn snapshot(view: Webview, state: State<'_, Arc<Desktop>>) -> Reply<Snapshot> {
    authorize(&view).map_err(|error| error.to_string())?;
    let mut snapshot = state.snapshot().await;
    snapshot.hls = state.hls_status(view.app_handle(), &snapshot).await;
    Ok(snapshot)
}

#[tauri::command]
async fn browse(view: Webview, state: State<'_, Arc<Desktop>>, action: Action) -> Reply<()> {
    authorize(&view).map_err(|error| error.to_string())?;
    let _guard = state.transitions.lock().await;
    perform(view.app_handle(), &state, action)
        .await
        .map_err(|error| error.to_string())
}

async fn perform(app: &AppHandle, state: &Arc<Desktop>, action: Action) -> Result<()> {
    match action {
        Action::NewTab => {
            state.add(app, Url::parse("about:blank")?, true)?;
            state.focus_address(app);
        }
        Action::CloseTab { id } => state.close_tab(app, &id)?,
        Action::SelectTab { id } => state.activate(app, &id)?,
        Action::Navigate { url } => state.navigate(app, &url)?,
        Action::Back => native::travel(&state.active_view(app)?, true)?,
        Action::Forward => native::travel(&state.active_view(app)?, false)?,
        Action::Reload => state.active_view(app)?.reload()?,
        Action::Stop => native::stop(&state.active_view(app)?)?,
        Action::Home => state.navigate(app, &state.settings().home)?,
        Action::Fullscreen => state.fullscreen(app, None)?,
        Action::Favorite => state.toggle_favorite()?,
        Action::ClearHistory => state.clear_history(),
        Action::ClearCache => state
            .engine
            .clear()
            .await
            .context("No se pudo limpiar la caché.")?,
        Action::CancelTransfer { id } => state.cancel_transfer(app, &id).await,
        Action::CancelDownload { id } => native::cancel_download(app, id)?,
        Action::DownloadHls => state.hls_download(app, false)?,
        Action::CancelHlsDownload => state.hls_download(app, true)?,
    }
    Ok(())
}

#[tauri::command]
async fn layout(view: Webview, state: State<'_, Arc<Desktop>>, region: Layout) -> Reply<()> {
    authorize(&view).map_err(|error| error.to_string())?;
    state
        .set_layout(view.app_handle(), region)
        .map_err(|error| error.to_string())
}

#[tauri::command]
async fn save_settings(
    view: Webview,
    state: State<'_, Arc<Desktop>>,
    mut settings: Settings,
) -> Reply<()> {
    authorize(&view).map_err(|error| error.to_string())?;
    let _guard = state.transitions.lock().await;
    settings.validate().map_err(|error| error.to_string())?;
    let before = state.settings();
    let home = Url::parse(&settings.home).map_err(|error| error.to_string())?;
    if !state.page_allowed(&home) {
        return Err("Dirección de inicio fuera del navegador.".into());
    }
    state
        .engine
        .configure(&settings)
        .await
        .map_err(|_| "No se pudo actualizar la caché.".to_owned())?;
    state.apply_settings(settings.clone());
    state
        .save()
        .await
        .map_err(|_| "No se pudo guardar el perfil.".to_owned())?;
    if before.adguard_enabled != settings.adguard_enabled {
        let site = state
            .active_view(view.app_handle())
            .map_err(|error| error.to_string())?;
        AdGuard::sync(&state, &site);
    }
    if before.enabled != settings.enabled
        || before.connections != settings.connections
        || before.speed_kib != settings.speed_kib
        || before.buffer_mib != settings.buffer_mib
        || before.cache_mib != settings.cache_mib
        || before.directory != settings.directory
        || before.timeout_seconds != settings.timeout_seconds
        || before.retries != settings.retries
    {
        state.reset_media(view.app_handle(), settings.enabled).await;
    }
    Ok(())
}

#[tauri::command]
async fn select_directory(view: Webview) -> Reply<Option<PathBuf>> {
    authorize(&view).map_err(|error| error.to_string())?;
    let (send, receive) = tokio::sync::oneshot::channel();
    view.app_handle()
        .dialog()
        .file()
        .set_parent(&view.window())
        .set_title("Carpeta de caché")
        .pick_folder(move |selected| {
            let _ = send.send(selected);
        });
    let folder = receive
        .await
        .map_err(|_| "No se pudo seleccionar la carpeta.".to_owned())?;
    folder
        .map(|item| item.into_path().map_err(|_| "Carpeta inválida.".to_owned()))
        .transpose()
}

fn register(app: &mut tauri::App) -> Result<()> {
    let profile_root = app.path().app_local_data_dir()?;
    #[cfg(debug_assertions)]
    let profile_root = std::env::var_os("FAST_ARIA2_TEST_DATA")
        .map(PathBuf::from)
        .unwrap_or(profile_root);
    let config_root = profile_root.join("state");
    std::fs::create_dir_all(&config_root)?;
    let profile_path = config_root.join("profile.json");
    let profile = Profile::load(&profile_path);
    let log = Log::default();
    log.set_level(profile.settings.log_level);
    let engine = tauri::async_runtime::block_on(Engine::start(
        packaged_aria(&std::env::current_exe()?),
        profile_root.join("cache"),
        &profile.settings,
        log.clone(),
    ))?;
    let blocker = AdGuard::new(&app.path().resource_dir()?);
    let desktop = Desktop::new(
        profile,
        profile_path,
        profile_root.join("browser"),
        blocker,
        engine,
    );
    app.manage(desktop.clone());
    let window = WindowBuilder::new(app, WINDOW)
        .title("Fast Aria2 Streamer")
        .inner_size(1240., 820.)
        .min_inner_size(740., 480.)
        .visible(false)
        .build()?;
    let user_interface = WebviewBuilder::new(CHROME, WebviewUrl::App("index.html".into()))
        .data_directory(profile_root.join("chrome"))
        .on_navigation(ui_url)
        .on_new_window(|_, _| NewWindowResponse::Deny)
        .devtools(false)
        .auto_resize();
    #[cfg(debug_assertions)]
    let user_interface =
        crate::browser::debug_browser_port(user_interface, "FAST_ARIA2_TEST_CHROME_PORT");
    window.add_child(
        user_interface,
        LogicalPosition::new(0., 0.),
        LogicalSize::new(1240., 820.),
    )?;
    desktop.restore_tabs(app.handle())?;
    let close_state = desktop.clone();
    let handle = app.handle().clone();
    window.on_window_event(move |event| {
        if let WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            if close_state.closing.swap(true, Ordering::AcqRel) {
                return;
            }
            let state = close_state.clone();
            let handle = handle.clone();
            tauri::async_runtime::spawn(async move {
                if state.save().await.is_err() {
                    state
                        .log
                        .push(Level::Error, "No se pudo guardar el perfil.");
                }
                state.engine.shutdown(state.settings().auto_clean).await;
                handle.exit(0);
            });
        }
    });
    window.show()?;
    log.push(Level::Info, "Aplicación iniciada.");
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if desktop.closing.load(Ordering::Acquire) {
                break;
            }
            if desktop.save().await.is_err() {
                desktop
                    .log
                    .push(Level::Error, "No se pudo guardar el perfil.");
            }
        }
    });
    Ok(())
}

pub fn run() {
    use windows::{
        Win32::{
            Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError},
            System::Threading::CreateMutexW,
        },
        core::w,
    };

    #[cfg(debug_assertions)]
    let test_mutex = std::env::var_os("FAST_ARIA2_TEST_DATA").map(|value| {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hasher = DefaultHasher::new();
        value.hash(&mut hasher);
        windows::core::HSTRING::from(format!(
            "Local\\Fast Aria2 Streamer Test {}",
            hasher.finish()
        ))
    });
    #[cfg(debug_assertions)]
    let mutex_name = test_mutex
        .as_ref()
        .map(|name| windows::core::PCWSTR(name.as_ptr()))
        .unwrap_or(w!("Local\\Fast Aria2 Streamer"));
    #[cfg(not(debug_assertions))]
    let mutex_name = w!("Local\\Fast Aria2 Streamer");
    let mutex = match unsafe { CreateMutexW(None, false, mutex_name) } {
        Ok(mutex) => mutex,
        Err(error) => {
            eprintln!("No se pudo iniciar la aplicación: {error}");
            return;
        }
    };
    let already = unsafe { GetLastError() } == ERROR_ALREADY_EXISTS;
    if !already {
        tauri::Builder::default()
            .plugin(tauri_plugin_dialog::init())
            .invoke_handler(tauri::generate_handler![
                snapshot,
                browse,
                layout,
                save_settings,
                select_directory
            ])
            .setup(|app| register(app).map_err(Into::into))
            .run(tauri::generate_context!())
            .expect("No se pudo iniciar Fast Aria2 Streamer");
    }
    let _ = unsafe { CloseHandle(mutex) };
}

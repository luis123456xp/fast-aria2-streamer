use crate::{
    browser::{Desktop, Download},
    media,
};
use anyhow::Result;
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use std::{cell::RefCell, collections::HashMap, path::Path, sync::Arc};
use tauri::{Manager, Webview};
use url::Url;
use uuid::Uuid;
use webview2_com::{self as callbacks, Microsoft::Web::WebView2::Win32::*};
use windows::{
    Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_ESCAPE, VK_F11},
    core::{BOOL, Interface, PWSTR, w},
};

thread_local! {
    static DOWNLOADS: RefCell<HashMap<String, ICoreWebView2DownloadOperation>> = RefCell::default();
}

pub fn attach(view: &Webview, state: Arc<Desktop>) -> Result<()> {
    let web = view.clone();
    let log = state.log.clone();
    view.with_webview(move |platform| {
        if configure(&platform.controller(), platform.environment(), &web, state).is_err() {
            log.push(
                crate::config::Level::Error,
                "No se pudo configurar una pestaña de WebView2.",
            );
            let _ = web.close();
        }
    })?;
    Ok(())
}

fn configure(
    controller: &ICoreWebView2Controller,
    environment: ICoreWebView2Environment,
    view: &Webview,
    state: Arc<Desktop>,
) -> windows::core::Result<()> {
    // WebView2 interfaces are used on the controller's UI thread.
    unsafe {
        let core = controller.CoreWebView2()?;
        let settings = core.Settings()?;
        settings.SetIsWebMessageEnabled(false)?;
        settings.SetAreHostObjectsAllowed(false)?;
        if crate::webview_stream::install(
            &core,
            environment,
            state.clone(),
            view.label().to_owned(),
        )
        .is_err()
        {
            state.log.push(
                crate::config::Level::Warn,
                "WebView2 no admite la ruta multimedia nativa.",
            );
        }

        let mut event = 0;
        let state_changed = state.clone();
        let view_changed = view.clone();
        core.add_SourceChanged(
            &callbacks::SourceChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(sender) = sender {
                    update_page(&state_changed, &view_changed, &sender, false);
                }
                Ok(())
            })),
            &mut event,
        )?;
        let state_changed = state.clone();
        let view_changed = view.clone();
        core.add_HistoryChanged(
            &callbacks::HistoryChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(sender) = sender {
                    update_page(&state_changed, &view_changed, &sender, false);
                }
                Ok(())
            })),
            &mut event,
        )?;
        let state_changed = state.clone();
        let view_changed = view.clone();
        core.add_DocumentTitleChanged(
            &callbacks::DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(sender) = sender {
                    update_page(&state_changed, &view_changed, &sender, false);
                }
                Ok(())
            })),
            &mut event,
        )?;
        let state_changed = state.clone();
        let view_changed = view.clone();
        core.add_NavigationCompleted(
            &callbacks::NavigationCompletedEventHandler::create(Box::new(move |sender, _| {
                if let Some(sender) = sender {
                    update_page(&state_changed, &view_changed, &sender, true);
                }
                Ok(())
            })),
            &mut event,
        )?;

        let state_changed = state.clone();
        let app = view.app_handle().clone();
        core.add_ContainsFullScreenElementChanged(
            &callbacks::ContainsFullScreenElementChangedEventHandler::create(Box::new(
                move |sender, _| {
                    if let Some(sender) = sender {
                        let mut fullscreen = BOOL::default();
                        sender.ContainsFullScreenElement(&mut fullscreen)?;
                        let _ = state_changed.fullscreen(&app, Some(fullscreen.as_bool()));
                    }
                    Ok(())
                },
            )),
            &mut event,
        )?;

        let state_keys = state.clone();
        let app_keys = view.app_handle().clone();
        controller.add_AcceleratorKeyPressed(
            &callbacks::AcceleratorKeyPressedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    let mut kind = COREWEBVIEW2_KEY_EVENT_KIND::default();
                    args.KeyEventKind(&mut kind)?;
                    if kind != COREWEBVIEW2_KEY_EVENT_KIND_KEY_DOWN {
                        return Ok(());
                    }
                    let mut key = 0;
                    args.VirtualKey(&mut key)?;
                    if key == u32::from(VK_F11.0) {
                        args.SetHandled(true)?;
                        let _ = state_keys.fullscreen(&app_keys, None);
                    } else if key == u32::from(VK_ESCAPE.0) {
                        let _ = state_keys.fullscreen(&app_keys, Some(false));
                    } else if key == u32::from(b'L') && GetKeyState(i32::from(VK_CONTROL.0)) < 0 {
                        args.SetHandled(true)?;
                        state_keys.focus_address(&app_keys);
                    }
                }
                Ok(())
            })),
            &mut event,
        )?;

        let listener_state = state.clone();
        let listener_view = view.clone();
        core.cast::<ICoreWebView2_2>()?
            .add_WebResourceResponseReceived(
                &callbacks::WebResourceResponseReceivedEventHandler::create(Box::new(
                    move |sender, args| {
                        if let (Some(sender), Some(args)) = (sender, args) {
                            observe(&listener_state, &listener_view, &sender, &args);
                        }
                        Ok(())
                    },
                )),
                &mut event,
            )?;

        core.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
            &callbacks::DownloadStartingEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    track_download(state.clone(), args.DownloadOperation()?)?;
                }
                Ok(())
            })),
            &mut event,
        )?;
    }
    Ok(())
}

pub(crate) fn string(
    get: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>,
) -> windows::core::Result<String> {
    let mut output = PWSTR::null();
    get(&mut output)?;
    Ok(callbacks::take_pwstr(output))
}

fn update_page(state: &Desktop, view: &Webview, sender: &ICoreWebView2, finished: bool) {
    unsafe {
        let Ok(address) = string(|ptr| sender.Source(ptr)) else {
            return;
        };
        let Ok(url) = Url::parse(&address) else {
            return;
        };
        let title = string(|ptr| sender.DocumentTitle(ptr)).unwrap_or_default();
        let mut back = BOOL::default();
        let mut forward = BOOL::default();
        let _ = sender.CanGoBack(&mut back);
        let _ = sender.CanGoForward(&mut forward);
        state.page_changed(
            view.app_handle(),
            view.label(),
            url,
            title,
            (back.as_bool(), forward.as_bool()),
            finished,
        );
    }
}

fn observe(
    state: &Arc<Desktop>,
    view: &Webview,
    core: &ICoreWebView2,
    args: &ICoreWebView2WebResourceResponseReceivedEventArgs,
) {
    unsafe {
        let Ok(response) = args.Response() else {
            return;
        };
        let mut code = 0;
        if response.StatusCode(&mut code).is_err() {
            return;
        }
        let Ok(headers) = response.Headers() else {
            return;
        };
        let Ok(request) = args.Request() else { return };
        if string(|ptr| request.Method(ptr)).ok().as_deref() != Some("GET") {
            return;
        }
        let Ok(address) = string(|ptr| request.Uri(ptr)) else {
            return;
        };
        if matches!(code, 301 | 302 | 303 | 307 | 308) {
            if let Ok(from) = Url::parse(&address)
                && let Ok(location) = string(|ptr| headers.GetHeader(w!("Location"), ptr))
                && let Ok(to) = from.join(&location)
            {
                state.redirected(view.label(), from, to);
            }
            return;
        }
        if !matches!(code, 200 | 206) {
            return;
        }
        let mime = string(|ptr| headers.GetHeader(w!("Content-Type"), ptr)).unwrap_or_default();
        let Some(mut source) = media::source(&address, &mime, HeaderMap::new()) else {
            return;
        };
        let Ok(document) = string(|ptr| core.Source(ptr)) else {
            return;
        };
        let Ok(document) = Url::parse(&document) else {
            return;
        };
        let origin = document.origin().ascii_serialization();
        source.allow_origin =
            string(|ptr| headers.GetHeader(w!("Access-Control-Allow-Origin"), ptr))
                .ok()
                .filter(|value| value == "*" || value == &origin);
        source.allow_credentials =
            string(|ptr| headers.GetHeader(w!("Access-Control-Allow-Credentials"), ptr))
                .ok()
                .as_deref()
                == Some("true");
        let Ok(request_headers) = request.Headers() else {
            return;
        };
        for (key, name) in [
            (w!("Cookie"), "cookie"),
            (w!("Referer"), "referer"),
            (w!("Origin"), "origin"),
            (w!("User-Agent"), "user-agent"),
            (w!("Authorization"), "authorization"),
            (w!("Accept"), "accept"),
            (w!("Accept-Language"), "accept-language"),
            (w!("Sec-Fetch-Site"), "sec-fetch-site"),
            (w!("Sec-Fetch-Dest"), "sec-fetch-dest"),
            (w!("Sec-Fetch-Mode"), "sec-fetch-mode"),
        ] {
            if let Ok(value) = string(|ptr| request_headers.GetHeader(key, ptr))
                && !value.is_empty()
                && let Ok(value) = HeaderValue::from_str(&value)
            {
                source.headers.insert(HeaderName::from_static(name), value);
            }
        }
        state.detected(view, document, source);
    }
}

fn track_download(
    state: Arc<Desktop>,
    operation: ICoreWebView2DownloadOperation,
) -> windows::core::Result<()> {
    let id = Uuid::new_v4().simple().to_string();
    update_download(&state, &id, &operation);
    DOWNLOADS.with(|downloads| downloads.borrow_mut().insert(id.clone(), operation.clone()));
    let bytes_state = state.clone();
    let bytes_id = id.clone();
    let mut event = 0;
    unsafe {
        operation.add_BytesReceivedChanged(
            &callbacks::BytesReceivedChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(sender) = sender {
                    update_download(&bytes_state, &bytes_id, &sender);
                }
                Ok(())
            })),
            &mut event,
        )?;
        operation.add_StateChanged(
            &callbacks::StateChangedEventHandler::create(Box::new(move |sender, _| {
                if let Some(sender) = sender
                    && update_download(&state, &id, &sender)
                {
                    DOWNLOADS.with(|downloads| downloads.borrow_mut().remove(&id));
                }
                Ok(())
            })),
            &mut event,
        )?;
    }
    Ok(())
}

fn update_download(state: &Desktop, id: &str, operation: &ICoreWebView2DownloadOperation) -> bool {
    let mut status = COREWEBVIEW2_DOWNLOAD_STATE::default();
    let mut bytes = 0;
    let mut total = 0;
    let file;
    unsafe {
        let _ = operation.State(&mut status);
        let _ = operation.BytesReceived(&mut bytes);
        let _ = operation.TotalBytesToReceive(&mut total);
        file = string(|ptr| operation.ResultFilePath(ptr)).unwrap_or_default();
    }
    let kind = match status {
        COREWEBVIEW2_DOWNLOAD_STATE_COMPLETED => "complete",
        COREWEBVIEW2_DOWNLOAD_STATE_INTERRUPTED => "interrupted",
        _ => "active",
    };
    let file = Path::new(&file)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("Archivo");
    state.add_download(Download {
        id: id.to_owned(),
        file: file.to_owned(),
        bytes: bytes.max(0) as u64,
        total: total.max(0) as u64,
        state: kind,
    });
    kind != "active"
}

pub fn cancel_download(app: &tauri::AppHandle, id: String) -> Result<()> {
    app.run_on_main_thread(move || {
        let operation = DOWNLOADS.with(|downloads| downloads.borrow().get(&id).cloned());
        if let Some(operation) = operation {
            let _ = unsafe { operation.Cancel() };
        }
    })?;
    Ok(())
}

pub fn travel(view: &Webview, back: bool) -> Result<()> {
    view.with_webview(move |platform| unsafe {
        if let Ok(core) = platform.controller().CoreWebView2() {
            let _ = if back {
                core.GoBack()
            } else {
                core.GoForward()
            };
        }
    })?;
    Ok(())
}

pub fn stop(view: &Webview) -> Result<()> {
    view.with_webview(move |platform| unsafe {
        if let Ok(core) = platform.controller().CoreWebView2() {
            let _ = core.Stop();
        }
    })?;
    Ok(())
}

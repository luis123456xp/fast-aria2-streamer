use crate::{browser::Desktop, config::Level, native};
use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
};
use tauri::Webview;
use webview2_com::{self as callbacks, Microsoft::Web::WebView2::Win32::*};
use windows::core::{HSTRING, Interface};

#[repr(u8)]
#[derive(Clone, Copy, PartialEq)]
enum Status {
    Loading,
    Active,
    Disabled,
    Unavailable,
}

pub struct AdGuard {
    directory: PathBuf,
    status: AtomicU8,
    busy: AtomicBool,
    started: AtomicBool,
}

impl AdGuard {
    pub fn new(resources: &Path) -> Self {
        let directory = resources.join("extensions/adguard");
        #[cfg(debug_assertions)]
        let directory = if directory.join("manifest.json").is_file() {
            directory
        } else {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("extensions/adguard")
        };
        Self {
            directory,
            status: AtomicU8::new(Status::Loading as u8),
            busy: AtomicBool::new(false),
            started: AtomicBool::new(false),
        }
    }

    pub fn status(&self) -> &'static str {
        match self.status.load(Ordering::Acquire) {
            status if status == Status::Active as u8 => "active",
            status if status == Status::Disabled as u8 => "disabled",
            status if status == Status::Unavailable as u8 => "unavailable",
            _ => "loading",
        }
    }

    pub fn initialize(state: &Arc<Desktop>, view: &Webview) {
        if !state.adguard.started.swap(true, Ordering::AcqRel) {
            Self::sync(state, view);
        }
    }

    pub fn sync(state: &Arc<Desktop>, view: &Webview) {
        if state.adguard.busy.swap(true, Ordering::AcqRel) {
            return;
        }
        state
            .adguard
            .status
            .store(Status::Loading as u8, Ordering::Release);
        let context = state.clone();
        let guard_view = view.clone();
        let scheduled = view.with_webview(move |platform| {
            let result = unsafe { platform.controller().CoreWebView2() }
                .and_then(|core| configure(&core, &context, &guard_view));
            if result.is_err() {
                complete(&context, &guard_view, Status::Unavailable);
            }
        });
        if scheduled.is_err() {
            complete(state, view, Status::Unavailable);
        }
    }
}

fn configure(
    core: &ICoreWebView2,
    state: &Arc<Desktop>,
    view: &Webview,
) -> windows::core::Result<()> {
    let profile =
        unsafe { core.cast::<ICoreWebView2_13>()?.Profile()? }.cast::<ICoreWebView2Profile7>()?;
    let callback_profile = profile.clone();
    let state = state.clone();
    let view = view.clone();
    unsafe {
        profile.GetBrowserExtensions(
            &callbacks::ProfileGetBrowserExtensionsCompletedHandler::create(Box::new(
                move |result, extensions| {
                    let outcome = result.and_then(|_| {
                        let Some(extensions) = extensions else {
                            return Err(windows::Win32::Foundation::E_FAIL.into());
                        };
                        let mut count = 0;
                        extensions.Count(&mut count)?;
                        for index in 0..count {
                            let extension = extensions.GetValueAtIndex(index)?;
                            if native::string(|ptr| extension.Name(ptr))?
                                .to_ascii_lowercase()
                                .contains("adguard")
                            {
                                return enable(extension, &state, &view);
                            }
                        }
                        if !state.settings().adguard_enabled {
                            complete(&state, &view, Status::Disabled);
                            return Ok(());
                        }
                        if !state.adguard.directory.join("manifest.json").is_file() {
                            complete(&state, &view, Status::Unavailable);
                            return Ok(());
                        }
                        let extension_path = HSTRING::from(state.adguard.directory.as_path());
                        let install_state = state.clone();
                        let install_view = view.clone();
                        callback_profile.AddBrowserExtension(
                            &extension_path,
                            &callbacks::ProfileAddBrowserExtensionCompletedHandler::create(
                                Box::new(move |status, extension| {
                                    let outcome = status.and_then(|_| {
                                        let Some(extension) = extension else {
                                            return Err(windows::Win32::Foundation::E_FAIL.into());
                                        };
                                        enable(extension, &install_state, &install_view)
                                    });
                                    if outcome.is_err() {
                                        complete(
                                            &install_state,
                                            &install_view,
                                            Status::Unavailable,
                                        );
                                    }
                                    Ok(())
                                }),
                            ),
                        )
                    });
                    if outcome.is_err() {
                        complete(&state, &view, Status::Unavailable);
                    }
                    Ok(())
                },
            )),
        )
    }
}

fn enable(
    extension: ICoreWebView2BrowserExtension,
    state: &Arc<Desktop>,
    view: &Webview,
) -> windows::core::Result<()> {
    let enabled = state.settings().adguard_enabled;
    let next = if enabled {
        Status::Active
    } else {
        Status::Disabled
    };
    let mut current = windows::core::BOOL::default();
    unsafe {
        extension.IsEnabled(&mut current)?;
    }
    if current.as_bool() == enabled {
        complete(state, view, next);
        return Ok(());
    }

    let state = state.clone();
    let view = view.clone();
    unsafe {
        extension.Enable(
            enabled,
            &callbacks::BrowserExtensionEnableCompletedHandler::create(Box::new(move |outcome| {
                complete(
                    &state,
                    &view,
                    if outcome.is_ok() {
                        next
                    } else {
                        Status::Unavailable
                    },
                );
                Ok(())
            })),
        )
    }
}

fn complete(state: &Arc<Desktop>, view: &Webview, status: Status) {
    state.adguard.status.store(status as u8, Ordering::Release);
    state.adguard.busy.store(false, Ordering::Release);
    if status == Status::Unavailable {
        state.log.push(
            Level::Warn,
            "WebView2 no pudo cargar el bloqueador AdGuard.",
        );
    } else if state.settings().adguard_enabled != (status == Status::Active) {
        AdGuard::sync(state, view);
    }
}

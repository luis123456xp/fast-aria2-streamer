use crate::{
    browser::Desktop,
    engine::{Engine, Session},
    http::bounds,
    media::PIECE_SIZE,
};
use bytes::Bytes;
use reqwest::header::HeaderValue;
use std::{
    ffi::c_void,
    sync::{Arc, Mutex},
};
use webview2_com::{self as callbacks, Microsoft::Web::WebView2::Win32::*};
use windows::{
    Win32::{
        Foundation::{E_ACCESSDENIED, E_FAIL, E_INVALIDARG, E_NOTIMPL, E_POINTER, S_FALSE, S_OK},
        System::Com::{
            IAgileObject, IAgileObject_Impl, ISequentialStream_Impl, IStream, IStream_Impl,
            LOCKTYPE, STATFLAG, STATSTG, STGC, STGTY_STREAM, STREAM_SEEK, STREAM_SEEK_CUR,
            STREAM_SEEK_END, STREAM_SEEK_SET,
        },
    },
    core::{HRESULT, HSTRING, Interface, Ref, implement, w},
};

pub const TOKEN_PARAMETER: &str = "__fast_aria2";

pub fn install(
    core: &ICoreWebView2,
    environment: ICoreWebView2Environment,
    state: Arc<Desktop>,
    label: String,
) -> windows::core::Result<()> {
    unsafe {
        core.cast::<ICoreWebView2_22>()?
            .AddWebResourceRequestedFilterWithRequestSourceKinds(
                w!("*__fast_aria2=*"),
                COREWEBVIEW2_WEB_RESOURCE_CONTEXT_MEDIA,
                COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_DOCUMENT,
            )?;
        let mut callback = 0;
        core.add_WebResourceRequested(
            &callbacks::WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                if let Some(args) = args {
                    respond(&environment, &state, &label, &args)?;
                }
                Ok(())
            })),
            &mut callback,
        )?;
    }
    Ok(())
}

fn respond(
    environment: &ICoreWebView2Environment,
    state: &Desktop,
    label: &str,
    args: &ICoreWebView2WebResourceRequestedEventArgs,
) -> windows::core::Result<()> {
    // The WebView2 event runs on the UI thread. Only headers and an agile stream are
    // created here. WebView2 can read the stream from a background thread.
    unsafe {
        let req = args.Request()?;
        let address = super::native::string(|ptr| req.Uri(ptr))?;
        let Ok(address) = url::Url::parse(&address) else {
            return Ok(());
        };
        let tagged = address.query_pairs().any(|(name, value)| {
            name == TOKEN_PARAMETER
                && value.len() == 32
                && value.bytes().all(|char| char.is_ascii_hexdigit())
        });
        if !tagged {
            return Ok(());
        }

        let Some(session) = state.native_session(label, address.as_str()) else {
            return args.SetResponse(&environment.CreateWebResourceResponse(
                None,
                410,
                w!("Gone"),
                w!("Cache-Control: no-store\r\nContent-Length: 0\r\n"),
            )?);
        };
        let size = session.resource.representation.size;
        let headers = req.Headers()?;
        let field = super::native::string(|ptr| headers.GetHeader(w!("Range"), ptr))
            .ok()
            .and_then(|value| HeaderValue::from_str(&value).ok());
        let Ok((start, end, partial)) = bounds(field.as_ref(), size) else {
            return args.SetResponse(&environment.CreateWebResourceResponse(
                None,
                416,
                w!("Invalid Range"),
                &HSTRING::from(format!(
                    "Content-Range: bytes */{size}\r\nContent-Length: 0\r\n"
                )),
            )?);
        };
        let method = super::native::string(|ptr| req.Method(ptr))?;
        // WebView2 reads the response stream before making the range available
        // to the player. Keep an open-ended range from buffering the whole file.
        let end = if partial {
            end.min((start / PIECE_SIZE + 2) * PIECE_SIZE - 1)
        } else {
            end
        };
        let length = end - start + 1;
        let mut reply = format!(
            "Content-Type: {}\r\nAccept-Ranges: bytes\r\nContent-Length: {length}\r\nCache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n",
            session.resource.source.mime
        );
        if partial {
            reply.push_str(&format!("Content-Range: bytes {start}-{end}/{size}\r\n"));
        }
        let source = &session.resource.source;
        if let Some(origin) = &source.allow_origin {
            reply.push_str(&format!("Access-Control-Allow-Origin: {origin}\r\n"));
            if source.allow_credentials {
                reply.push_str("Access-Control-Allow-Credentials: true\r\n");
            }
        }
        if method == "GET" && !partial && length > 2 * PIECE_SIZE {
            return args.SetResponse(&environment.CreateWebResourceResponse(
                None,
                503,
                w!("Media range required"),
                w!("Cache-Control: no-store\r\nContent-Length: 0\r\n"),
            )?);
        }
        let stream = if method == "HEAD" {
            None
        } else {
            Some(MediaStream::new(state.engine.clone(), session, start, length).into())
        };
        let (code, reason) = if partial {
            (206, w!("Partial Content"))
        } else {
            (200, w!("OK"))
        };
        let response = environment.CreateWebResourceResponse(
            stream.as_ref(),
            code,
            reason,
            &HSTRING::from(reply),
        )?;
        args.SetResponse(&response)
    }
}

#[derive(Clone, Default)]
struct Cursor {
    offset: u64,
    piece: Option<(u64, Bytes)>,
}

#[implement(IStream, IAgileObject)]
struct MediaStream {
    engine: Arc<Engine>,
    session: Arc<Session>,
    start: u64,
    length: u64,
    cursor: Mutex<Cursor>,
}

impl MediaStream {
    fn new(engine: Arc<Engine>, session: Arc<Session>, start: u64, length: u64) -> Self {
        Self {
            engine,
            session,
            start,
            length,
            cursor: Mutex::default(),
        }
    }
}

impl IAgileObject_Impl for MediaStream_Impl {}

impl ISequentialStream_Impl for MediaStream_Impl {
    fn Read(&self, pointer: *mut c_void, requested: u32, read: *mut u32) -> HRESULT {
        if !read.is_null() {
            unsafe {
                *read = 0;
            }
        }
        if requested == 0 {
            return S_OK;
        }
        if pointer.is_null() {
            return E_POINTER;
        }
        let mut cursor = self
            .cursor
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let mut written = 0u32;
        while written < requested && cursor.offset < self.length {
            let absolute = self.start + cursor.offset;
            let index = absolute / PIECE_SIZE;
            if !cursor
                .piece
                .as_ref()
                .is_some_and(|(current, _)| *current == index)
            {
                let data = tauri::async_runtime::handle().block_on(async {
                    let data = tokio::select! {
                        _ = self.session.cancel.cancelled() => Err(anyhow::anyhow!("cancelled")),
                        result = self.engine.get_piece(&self.session.resource, index) => result,
                    }?;
                    self.session.cursor(absolute);
                    self.engine
                        .prefetch(self.session.resource.clone(), index + 1);
                    Ok::<_, anyhow::Error>(data)
                });
                let Ok(data) = data else { return E_FAIL };
                cursor.piece = Some((index, data));
            }
            let Some((_, piece)) = &cursor.piece else {
                return E_FAIL;
            };
            let within = (absolute % PIECE_SIZE) as usize;
            if within >= piece.len() {
                return E_FAIL;
            }
            let count = (piece.len() - within)
                .min((requested - written) as usize)
                .min((self.length - cursor.offset) as usize);
            unsafe {
                std::ptr::copy_nonoverlapping(
                    piece.as_ptr().add(within),
                    pointer.cast::<u8>().add(written as usize),
                    count,
                );
            }
            written += count as u32;
            cursor.offset += count as u64;
        }
        if !read.is_null() {
            unsafe {
                *read = written;
            }
        }
        if written == requested { S_OK } else { S_FALSE }
    }

    fn Write(&self, _: *const c_void, _: u32, _: *mut u32) -> HRESULT {
        E_ACCESSDENIED
    }
}

impl IStream_Impl for MediaStream_Impl {
    fn Seek(
        &self,
        offset: i64,
        origin: STREAM_SEEK,
        result: *mut u64,
    ) -> windows::core::Result<()> {
        let mut cursor = self
            .cursor
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let base = match origin {
            STREAM_SEEK_SET => 0,
            STREAM_SEEK_CUR => cursor.offset,
            STREAM_SEEK_END => self.length,
            _ => return Err(E_INVALIDARG.into()),
        };
        cursor.offset = base.checked_add_signed(offset).ok_or(E_INVALIDARG)?;
        if !result.is_null() {
            unsafe {
                *result = cursor.offset;
            }
        }
        Ok(())
    }

    fn SetSize(&self, _: u64) -> windows::core::Result<()> {
        Err(E_ACCESSDENIED.into())
    }

    fn CopyTo(
        &self,
        target: Ref<IStream>,
        mut requested: u64,
        read: *mut u64,
        written: *mut u64,
    ) -> windows::core::Result<()> {
        let target = target.ok()?;
        let mut buffer = vec![0u8; 64 * 1024];
        let (mut total_read, mut total_written) = (0, 0);
        while requested > 0 {
            let mut count = 0;
            self.Read(
                buffer.as_mut_ptr().cast(),
                requested.min(buffer.len() as u64) as u32,
                &mut count,
            )
            .ok()?;
            if count == 0 {
                break;
            }
            let mut stored = 0;
            unsafe {
                target
                    .Write(buffer.as_ptr().cast(), count, Some(&mut stored))
                    .ok()?;
            }
            total_read += u64::from(count);
            total_written += u64::from(stored);
            if stored != count {
                return Err(E_FAIL.into());
            }
            requested -= u64::from(count);
        }
        if !read.is_null() {
            unsafe {
                *read = total_read;
            }
        }
        if !written.is_null() {
            unsafe {
                *written = total_written;
            }
        }
        Ok(())
    }

    fn Commit(&self, _: &STGC) -> windows::core::Result<()> {
        Ok(())
    }
    fn Revert(&self) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn LockRegion(&self, _: u64, _: u64, _: &LOCKTYPE) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }
    fn UnlockRegion(&self, _: u64, _: u64, _: u32) -> windows::core::Result<()> {
        Err(E_NOTIMPL.into())
    }

    fn Stat(&self, result: *mut STATSTG, _: &STATFLAG) -> windows::core::Result<()> {
        if result.is_null() {
            return Err(E_POINTER.into());
        }
        unsafe {
            *result = STATSTG {
                r#type: STGTY_STREAM.0 as u32,
                cbSize: self.length,
                ..STATSTG::default()
            };
        }
        Ok(())
    }

    fn Clone(&self) -> windows::core::Result<IStream> {
        let cursor = self
            .cursor
            .lock()
            .unwrap_or_else(|poison| poison.into_inner())
            .clone();
        Ok(MediaStream {
            engine: self.engine.clone(),
            session: self.session.clone(),
            start: self.start,
            length: self.length,
            cursor: Mutex::new(cursor),
        }
        .into())
    }
}

use crate::{
    engine::{Engine, Session},
    media::PIECE_SIZE,
};
use axum::{
    Router,
    body::Body,
    extract::{Path, State},
    http::{HeaderMap, HeaderValue, Method, Response, StatusCode, header},
    response::IntoResponse,
    routing::get,
};
use bytes::Bytes;
use futures_util::stream;
use std::{io, sync::Arc};

pub fn router(engine: Arc<Engine>) -> Router {
    Router::new()
        .route("/media/{token}", get(media).options(preflight))
        .route("/piece/{token}", get(piece))
        .with_state(engine)
}

pub(crate) fn bounds(range: Option<&HeaderValue>, size: u64) -> Result<(u64, u64, bool), ()> {
    let last = size.checked_sub(1).ok_or(())?;
    let Some(range) = range else {
        return Ok((0, last, false));
    };
    let (a, b) = range
        .to_str()
        .map_err(|_| ())?
        .strip_prefix("bytes=")
        .and_then(|value| value.split_once('-'))
        .ok_or(())?;
    let parse = |text: &str| {
        if text.bytes().all(|byte| byte.is_ascii_digit()) {
            text.parse::<u64>().map_err(|_| ())
        } else {
            Err(())
        }
    };
    if a.is_empty() {
        let suffix = parse(b)?;
        if suffix == 0 {
            return Err(());
        }
        return Ok((size.saturating_sub(suffix), last, true));
    }
    let start = parse(a)?;
    let end = if b.is_empty() {
        last
    } else {
        parse(b)?.min(last)
    };
    if start > end {
        return Err(());
    }
    Ok((start, end, true))
}

fn loopback(engine: &Engine, headers: &HeaderMap) -> bool {
    headers
        .get(header::HOST)
        .is_some_and(|value| value == &engine.address.to_string())
}

fn cors(response: &mut Response<Body>, headers: &HeaderMap, session: &Session) {
    let incoming = headers.get(header::ORIGIN);
    if let Some(origin) = incoming.filter(|value| value.as_bytes() == session.origin.as_bytes()) {
        let output = response.headers_mut();
        output.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, origin.clone());
        output.insert(header::VARY, HeaderValue::from_static("Origin"));
        output.insert(
            header::ACCESS_CONTROL_ALLOW_METHODS,
            HeaderValue::from_static("GET, HEAD"),
        );
        output.insert(
            header::ACCESS_CONTROL_ALLOW_HEADERS,
            HeaderValue::from_static("Range"),
        );
        output.insert(
            header::ACCESS_CONTROL_ALLOW_CREDENTIALS,
            HeaderValue::from_static("true"),
        );
        output.insert(
            header::ACCESS_CONTROL_EXPOSE_HEADERS,
            HeaderValue::from_static("Accept-Ranges, Content-Range, Content-Length"),
        );
    }
}

async fn preflight(
    State(engine): State<Arc<Engine>>,
    Path(token): Path<String>,
    headers: HeaderMap,
) -> Response<Body> {
    if loopback(&engine, &headers)
        && let Some(session) = engine.session(&token).await
    {
        let mut response = StatusCode::NO_CONTENT.into_response();
        cors(&mut response, &headers, &session);
        return response;
    }
    StatusCode::NOT_FOUND.into_response()
}

async fn media(
    State(engine): State<Arc<Engine>>,
    Path(token): Path<String>,
    method: Method,
    headers: HeaderMap,
) -> Response<Body> {
    if !loopback(&engine, &headers) {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(session) = engine.session(&token).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let size = session.resource.representation.size;
    let mut response = match bounds(headers.get(header::RANGE), size) {
        Ok((start, end, partial)) => {
            let status = if partial {
                StatusCode::PARTIAL_CONTENT
            } else {
                StatusCode::OK
            };
            let mut builder = Response::builder()
                .status(status)
                .header(header::ACCEPT_RANGES, "bytes")
                .header(header::CONTENT_LENGTH, end - start + 1)
                .header(header::CONTENT_TYPE, session.resource.source.mime)
                .header(header::CACHE_CONTROL, "no-store")
                .header("x-content-type-options", "nosniff");
            if partial {
                builder =
                    builder.header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{size}"))
            }
            if method == Method::HEAD {
                builder.body(Body::empty()).unwrap()
            } else {
                let index = start / PIECE_SIZE;
                let first = tokio::select! {
                    _ = session.cancel.cancelled() => return StatusCode::GONE.into_response(),
                    result = engine.get_piece(&session.resource, index) => match result {
                        Ok(piece) => piece,
                        Err(_) => return StatusCode::BAD_GATEWAY.into_response(),
                    }
                };
                let body = stream::try_unfold(
                    (engine, session.clone(), start, Some(first)),
                    move |(engine, session, offset, first)| async move {
                        if offset > end {
                            return Ok(None);
                        }
                        if session.cancel.is_cancelled() {
                            return Err(io::Error::from(io::ErrorKind::Interrupted));
                        }
                        let index = offset / PIECE_SIZE;
                        let data = if let Some(data) = first {
                            data
                        } else {
                            tokio::select! {
                                _ = session.cancel.cancelled() => return Err(io::Error::from(io::ErrorKind::Interrupted)),
                                result = engine.get_piece(&session.resource, index) => result.map_err(io::Error::other)?,
                            }
                        };
                        let from = (offset % PIECE_SIZE) as usize;
                        let len = (end - offset + 1).min((data.len() - from) as u64) as usize;
                        session.cursor(offset);
                        engine.prefetch(session.resource.clone(), index + 1);
                        Ok(Some((
                            data.slice(from..from + len),
                            (engine, session, offset + len as u64, None),
                        )))
                    },
                );
                builder.body(Body::from_stream(body)).unwrap()
            }
        }
        Err(()) => Response::builder()
            .status(StatusCode::RANGE_NOT_SATISFIABLE)
            .header(header::CONTENT_RANGE, format!("bytes */{size}"))
            .header(header::ACCEPT_RANGES, "bytes")
            .body(Body::empty())
            .unwrap(),
    };
    cors(&mut response, &headers, &session);
    response
}

async fn piece(
    State(engine): State<Arc<Engine>>,
    Path(token): Path<String>,
    method: Method,
    headers: HeaderMap,
) -> Response<Body> {
    if method != Method::GET || headers.contains_key(header::ORIGIN) || !loopback(&engine, &headers)
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let Some(upstream) = engine.upstream(&token).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let connection = upstream.resource.begin_connection();
    let length = upstream.end - upstream.start + 1;
    let Ok(response) = engine.upstream_response(&upstream).await else {
        return StatusCode::BAD_GATEWAY.into_response();
    };

    let body = stream::try_unfold(
        (upstream, response, length, connection),
        |(upstream, mut response, remaining, connection)| async move {
            if remaining == 0 {
                return Ok(None);
            }
            let data: Bytes = tokio::select! {
                _ = upstream.cancel.cancelled() => return Err(io::Error::from(io::ErrorKind::Interrupted)),
                result = response.chunk() => result.map_err(io::Error::other)?
                    .ok_or_else(|| io::Error::from(io::ErrorKind::UnexpectedEof))?,
            };
            let rest = remaining
                .checked_sub(data.len() as u64)
                .ok_or_else(|| io::Error::from(io::ErrorKind::InvalidData))?;
            tokio::select! {
                _ = upstream.cancel.cancelled() => return Err(io::Error::from(io::ErrorKind::Interrupted)),
                _ = upstream.resource.count_bytes(data.len()) => (),
            }
            Ok(Some((data, (upstream, response, rest, connection))))
        },
    );
    Response::builder()
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, length)
        .body(Body::from_stream(body))
        .unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_closed_open_suffix_and_invalid_ranges() {
        let range = |value: &'static str| bounds(Some(&HeaderValue::from_static(value)), 10);
        assert_eq!(bounds(None, 10), Ok((0, 9, false)));
        assert_eq!(range("bytes=4-6"), Ok((4, 6, true)));
        assert_eq!(range("bytes=4-95"), Ok((4, 9, true)));
        assert_eq!(range("bytes=4-"), Ok((4, 9, true)));
        assert_eq!(range("bytes=-4"), Ok((6, 9, true)));
        assert_eq!(range("bytes=-400"), Ok((0, 9, true)));
        for bad in [
            "bytes=10-",
            "bytes=4-2",
            "bytes=0-1,4-5",
            "bytes=-0",
            "bytes=+2-",
            "items=1-2",
        ] {
            assert_eq!(range(bad), Err(()));
        }
    }
}

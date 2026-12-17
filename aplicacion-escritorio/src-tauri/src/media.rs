use crate::config::web_url;
use anyhow::{Result, bail, ensure};
use reqwest::{
    Client, Response,
    header::{self, HeaderMap, HeaderValue},
};
use std::time::Duration;
use url::Url;

pub const PIECE_SIZE: u64 = 1024 * 1024;

#[derive(Clone)]
pub struct Source {
    pub url: Url,
    pub mime: &'static str,
    pub headers: HeaderMap,
    pub allow_origin: Option<String>,
    pub allow_credentials: bool,
}

pub fn source(url: &str, mime: &str, headers: HeaderMap) -> Option<Source> {
    let mut url = web_url(url).ok()?;
    url.set_fragment(None);
    let mime = match mime.split(';').next()?.trim().to_ascii_lowercase().as_str() {
        "video/mp4" | "video/x-m4v" => "video/mp4",
        "video/webm" => "video/webm",
        "video/ogg" => "video/ogg",
        "application/octet-stream" | "" => {
            let name = url.path().trim_end_matches('/').to_ascii_lowercase();
            if name.ends_with(".mp4") || name.ends_with(".m4v") {
                "video/mp4"
            } else if name.ends_with(".webm") {
                "video/webm"
            } else if name.ends_with(".ogv") {
                "video/ogg"
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some(Source {
        url,
        mime,
        headers,
        allow_origin: None,
        allow_credentials: false,
    })
}

#[derive(Clone)]
pub struct Representation {
    pub size: u64,
    validator: Option<HeaderValue>,
}

pub async fn probe(client: &Client, source: &Source, timeout: Duration) -> Result<Representation> {
    let response = request(client, source, 0, 0, None, timeout).await?;
    let (start, end, total) = response_range(&response)?;
    ensure!(
        start == 0 && end == 0 && total > 1,
        "unsupported source range"
    );
    let validator = response
        .headers()
        .get(header::ETAG)
        .filter(|etag| etag.as_bytes().first() == Some(&b'"'))
        .cloned()
        .or_else(|| response.headers().get(header::LAST_MODIFIED).cloned());
    Ok(Representation {
        size: total,
        validator,
    })
}

pub async fn piece(
    client: &Client,
    source: &Source,
    representation: &Representation,
    start: u64,
    end: u64,
    timeout: Duration,
) -> Result<Response> {
    let response = request(
        client,
        source,
        start,
        end,
        representation.validator.as_ref(),
        timeout,
    )
    .await?;
    ensure!(
        response_range(&response)? == (start, end, representation.size),
        "unexpected content range"
    );
    Ok(response)
}

async fn request(
    client: &Client,
    source: &Source,
    start: u64,
    end: u64,
    validator: Option<&HeaderValue>,
    timeout: Duration,
) -> Result<Response> {
    let mut request = client
        .get(source.url.clone())
        .headers(source.headers.clone())
        .header(header::RANGE, format!("bytes={start}-{end}"))
        .header(header::ACCEPT_ENCODING, "identity")
        .timeout(timeout);
    if let Some(validator) = validator {
        request = request.header(header::IF_RANGE, validator);
    }
    Ok(request.send().await?)
}

fn response_range(response: &Response) -> Result<(u64, u64, u64)> {
    ensure!(response.status() == 206, "range rejected");
    ensure!(
        response
            .headers()
            .get(header::CONTENT_ENCODING)
            .is_none_or(|value| value == "identity"),
        "encoded video range"
    );
    let field = response
        .headers()
        .get(header::CONTENT_RANGE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    let Some((range, total)) = field
        .strip_prefix("bytes ")
        .and_then(|value| value.split_once('/'))
    else {
        bail!("content range missing");
    };
    let (start, end) = range
        .split_once('-')
        .ok_or_else(|| anyhow::anyhow!("invalid range"))?;
    let (start, end, total): (u64, u64, u64) = (start.parse()?, end.parse()?, total.parse()?);
    ensure!(start <= end && end < total, "invalid range");
    if let Some(length) = response.content_length() {
        ensure!(length == end - start + 1, "unexpected range length");
    }
    Ok((start, end, total))
}

impl Representation {
    pub fn cache_version(&self) -> &[u8] {
        self.validator.as_ref().map_or(&[], HeaderValue::as_bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_direct_supported_formats() {
        assert!(
            source(
                "https://test.invalid/get_file/a_1080p.mp4/?signature=value",
                "application/octet-stream",
                HeaderMap::new()
            )
            .is_some()
        );
        assert!(source("https://test.invalid/a.MP4?temp=x", "", HeaderMap::new()).is_some());
        assert!(
            source(
                "https://test.invalid/opaque",
                "video/webm; a=b",
                HeaderMap::new()
            )
            .is_some()
        );
        assert!(
            source(
                "https://test.invalid/a.m3u8",
                "application/vnd.apple.mpegurl",
                HeaderMap::new()
            )
            .is_none()
        );
        assert!(
            source(
                "blob:https://test.invalid/123",
                "video/mp4",
                HeaderMap::new()
            )
            .is_none()
        );
        assert!(
            source(
                "https://u:p@test.invalid/a.mp4",
                "video/mp4",
                HeaderMap::new()
            )
            .is_none()
        );
    }
}

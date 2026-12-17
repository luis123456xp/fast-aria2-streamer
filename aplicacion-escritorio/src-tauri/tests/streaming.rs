use axum::{
    Router,
    body::Body,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
    routing::get,
};
use fast_aria2_streamer::{cache::Cache, config::Settings, engine::Engine, logs::Log, media};
use reqwest::Client;
use std::{
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};
use tempfile::tempdir;

const LEN: u64 = media::PIECE_SIZE * 5 + 357;

#[derive(Default)]
struct Fixture {
    ranges: Mutex<Vec<(u64, u64)>>,
    interrupted: AtomicBool,
}

async fn origin(State(fixture): State<Arc<Fixture>>, headers: HeaderMap) -> Response {
    if headers
        .get(header::COOKIE)
        .is_none_or(|cookie| cookie != "test_session=ok")
    {
        return StatusCode::FORBIDDEN.into_response();
    }
    let Some(range) = headers
        .get(header::RANGE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("bytes="))
        .and_then(|value| value.split_once('-'))
    else {
        return StatusCode::OK.into_response();
    };
    let (start, end): (u64, u64) = (range.0.parse().unwrap(), range.1.parse().unwrap());
    fixture.ranges.lock().unwrap().push((start, end));
    let body = (start..=end)
        .map(|offset| (offset % 251) as u8)
        .collect::<Vec<_>>();
    if start == 3 * media::PIECE_SIZE && !fixture.interrupted.swap(true, Ordering::AcqRel) {
        return StatusCode::SERVICE_UNAVAILABLE.into_response();
    }
    Response::builder()
        .status(206)
        .header(header::CONTENT_TYPE, "video/mp4")
        .header(header::CONTENT_LENGTH, end - start + 1)
        .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{LEN}"))
        .header(header::ETAG, r#""fixture-v1""#)
        .body(Body::from(body))
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn authorized_ranges_start_before_completion_seek_retry_and_reuse() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin_addr = listener.local_addr().unwrap();
    let fixture = Arc::new(Fixture::default());
    let server = {
        let fixture = fixture.clone();
        tokio::spawn(async move {
            axum::serve(
                listener,
                Router::new()
                    .route("/video.mp4", get(origin))
                    .with_state(fixture),
            )
            .await
            .unwrap()
        })
    };

    let temp = tempdir().unwrap();
    let settings = Settings {
        buffer_mib: 1,
        connections: 3,
        ..Settings::default()
    };
    let aria = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin/aria2c-x86_64-pc-windows-msvc.exe");
    let engine = Engine::start(aria, temp.path().to_path_buf(), &settings, Log::default())
        .await
        .unwrap();
    let url = format!("http://{origin_addr}/video.mp4");
    let unprivileged = media::source(&url, "video/mp4", HeaderMap::new()).unwrap();
    assert!(
        engine
            .register(
                "unauthorized".into(),
                "null".into(),
                unprivileged,
                settings.clone()
            )
            .await
            .is_err()
    );
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, "test_session=ok".parse().unwrap());
    let source = media::source(&url, "video/mp4", headers).unwrap();
    let session = engine
        .register(
            "tab-one".into(),
            "https://test.invalid".into(),
            source.clone(),
            settings.clone(),
        )
        .await
        .unwrap();
    let player = engine.playback_url(&session);
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(15))
        .build()
        .unwrap();

    let head = client.head(&player).send().await.unwrap();
    assert_eq!(head.status(), 200);
    assert_eq!(head.headers()[header::CONTENT_LENGTH], LEN.to_string());
    assert_eq!(
        client
            .get(format!("http://{}/media/invalid", engine.address))
            .send()
            .await
            .unwrap()
            .status(),
        404
    );

    let response = client
        .get(&player)
        .header(header::RANGE, "bytes=0-4095")
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::PARTIAL_CONTENT);
    assert_eq!(
        response.headers()[header::CONTENT_RANGE],
        format!("bytes 0-4095/{LEN}")
    );
    assert_eq!(response.headers()[header::CONTENT_TYPE], "video/mp4");
    assert_eq!(response.bytes().await.unwrap()[1000], (1000 % 251) as u8);
    let offset = 3 * media::PIECE_SIZE + 55;
    let seek = client
        .get(&player)
        .header(header::RANGE, format!("bytes={offset}-{}", offset + 511))
        .send()
        .await
        .unwrap();
    assert_eq!(seek.status(), 206);
    assert_eq!(seek.bytes().await.unwrap()[0], (offset % 251) as u8);
    assert!(fixture.interrupted.load(Ordering::Acquire));

    let reopened = engine
        .register("tab-two".into(), "null".into(), source, settings)
        .await
        .unwrap();
    assert!(Arc::ptr_eq(&session.resource, &reopened.resource));
    let replay = engine.playback_url(&reopened);
    let replayed = client
        .get(&replay)
        .header(header::RANGE, "bytes=0-1023")
        .send()
        .await
        .unwrap();
    assert_eq!(replayed.status(), 206);
    assert_eq!(replayed.bytes().await.unwrap().len(), 1024);
    assert_eq!(
        fixture
            .ranges
            .lock()
            .unwrap()
            .iter()
            .filter(|pair| **pair == (0, media::PIECE_SIZE - 1))
            .count(),
        1
    );

    let back = client
        .get(&player)
        .header(header::RANGE, "bytes=-10")
        .send()
        .await
        .unwrap();
    assert_eq!(back.status(), 206);
    assert_eq!(back.bytes().await.unwrap().len(), 10);
    assert_eq!(
        client
            .get(&player)
            .header(header::RANGE, "bytes=8-2")
            .send()
            .await
            .unwrap()
            .status(),
        416
    );
    engine.release_owner("tab-one").await;
    assert_eq!(client.get(player).send().await.unwrap().status(), 404);
    assert_eq!(client.head(replay).send().await.unwrap().status(), 200);
    assert!(engine.snapshot().await.1 > 0);
    engine.shutdown(true).await;
    assert_eq!(engine.snapshot().await.1, 0);
    server.abort();
}

const FULL_LEN: u64 = media::PIECE_SIZE * 70 + 529;

#[derive(Default)]
struct Throttled {
    ranges: Mutex<Vec<(u64, u64)>>,
    active: AtomicUsize,
    peak: AtomicUsize,
}

struct InFlight(Arc<Throttled>);

impl Drop for InFlight {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::Relaxed);
    }
}

async fn throttled_origin(State(fixture): State<Arc<Throttled>>, headers: HeaderMap) -> Response {
    let field = headers[header::RANGE].to_str().unwrap();
    let (start, end) = field
        .strip_prefix("bytes=")
        .unwrap()
        .split_once('-')
        .unwrap();
    let (start, end): (u64, u64) = (start.parse().unwrap(), end.parse().unwrap());
    fixture.ranges.lock().unwrap().push((start, end));
    let body = if start == end {
        Body::from(vec![(start % 251) as u8])
    } else {
        let active = fixture.active.fetch_add(1, Ordering::Relaxed) + 1;
        fixture.peak.fetch_max(active, Ordering::Relaxed);
        let chunks = futures_util::stream::unfold(
            (InFlight(fixture), start),
            move |(request, offset)| async move {
                if offset > end {
                    return None;
                }
                tokio::time::sleep(Duration::from_millis(90)).await;
                let next = (offset + 64 * 1024).min(end + 1);
                let bytes: bytes::Bytes = (offset..next)
                    .map(|byte| (byte % 251) as u8)
                    .collect::<Vec<_>>()
                    .into();
                Some((Ok::<_, std::convert::Infallible>(bytes), (request, next)))
            },
        );
        Body::from_stream(chunks)
    };
    Response::builder()
        .status(206)
        .header(header::CONTENT_TYPE, "video/mp4")
        .header(header::CONTENT_LENGTH, end - start + 1)
        .header(
            header::CONTENT_RANGE,
            format!("bytes {start}-{end}/{FULL_LEN}"),
        )
        .header(header::ETAG, r#""throttled-v1""#)
        .body(body)
        .unwrap()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paused_player_fills_cache_using_all_connections_and_prioritizes_seek() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let fixture = Arc::new(Throttled::default());
    let router = Router::new()
        .route("/video.mp4", get(throttled_origin))
        .with_state(fixture.clone());
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    let temp = tempdir().unwrap();
    let settings = Settings {
        buffer_mib: 20,
        connections: 16,
        ..Settings::default()
    };
    let aria = Path::new(env!("CARGO_MANIFEST_DIR")).join("bin/aria2c-x86_64-pc-windows-msvc.exe");
    let engine = Engine::start(
        aria.clone(),
        temp.path().to_path_buf(),
        &settings,
        Log::default(),
    )
    .await
    .unwrap();
    let source = media::source(
        &format!("http://{address}/video.mp4"),
        "video/mp4",
        HeaderMap::new(),
    )
    .unwrap();
    let session = engine
        .register(
            "tab".into(),
            "null".into(),
            source.clone(),
            settings.clone(),
        )
        .await
        .unwrap();
    let started = Instant::now();
    let prime = {
        let (engine, session) = (engine.clone(), session.clone());
        tokio::spawn(async move { engine.prime(&session).await.unwrap() })
    };
    let monitor = {
        let (engine, fixture) = (engine.clone(), fixture.clone());
        tokio::spawn(async move {
            let (mut full_samples, mut peak_speed) = (0, 0);
            loop {
                let transfer = engine.snapshot().await.0.remove(0);
                peak_speed = peak_speed.max(transfer.speed);
                if fixture.active.load(Ordering::Relaxed) == 16 {
                    full_samples += 1;
                }
                if transfer.fully_cached {
                    return (full_samples, peak_speed);
                }
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        })
    };
    tokio::time::timeout(Duration::from_secs(6), async {
        while fixture.peak.load(Ordering::Relaxed) < settings.connections {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("all 16 connections start together");

    let progress = engine.snapshot().await.0.remove(0);
    assert!(!progress.fully_cached);
    assert!(progress.cached_bytes < FULL_LEN / 2);

    let offset = 68 * media::PIECE_SIZE + 55;
    let client = Client::builder()
        .no_proxy()
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let response = client
        .get(engine.playback_url(&session))
        .header(header::RANGE, format!("bytes={offset}-{}", offset + 511))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), 206);
    let bytes = response.bytes().await.unwrap();
    assert_eq!(bytes.len(), 512);
    assert_eq!(bytes[0], (offset % 251) as u8);
    prime.await.unwrap();
    let elapsed_at_seek = started.elapsed();
    {
        let ranges = fixture.ranges.lock().unwrap();
        assert_eq!(ranges[1].0, 0);
        let seek_index = ranges
            .iter()
            .position(|(start, _)| *start == 68 * media::PIECE_SIZE)
            .unwrap();
        assert!(
            seek_index <= settings.connections + 2,
            "seek was queued at {seek_index}"
        );
    }

    // The player now makes no further requests, as when playback is paused.
    let done = tokio::time::timeout(Duration::from_secs(12), async {
        loop {
            let (mut transfers, disk_bytes) = engine.snapshot().await;
            let transfer = transfers.remove(0);
            if transfer.fully_cached {
                break (transfer, disk_bytes);
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("full download must finish without playback requests");
    assert_eq!(done.0.cached_bytes, FULL_LEN);
    assert_eq!(done.1, FULL_LEN);
    assert_eq!(fixture.peak.load(Ordering::Relaxed), 16);
    let mut ranges = fixture.ranges.lock().unwrap().clone();
    ranges.sort_unstable();
    assert_eq!(ranges[0], (0, 0));
    assert_eq!(
        ranges.len(),
        1 + FULL_LEN.div_ceil(media::PIECE_SIZE) as usize
    );
    for (index, actual) in ranges[1..].iter().enumerate() {
        let start = index as u64 * media::PIECE_SIZE;
        assert_eq!(
            *actual,
            (start, (start + media::PIECE_SIZE).min(FULL_LEN) - 1)
        );
    }
    let elapsed = started.elapsed();
    let (full_samples, peak_speed) = monitor.await.unwrap();
    assert!(
        full_samples >= 5,
        "16 simultaneous connections should persist across samples"
    );
    eprintln!(
        "fixture: 16 peak ({full_samples} samples), seek in {elapsed_at_seek:.2?}, full in {elapsed:.2?}, {:.2} MiB/s including startup and tail, {:.2} MiB/s peak in 1 s samples",
        FULL_LEN as f64 / media::PIECE_SIZE as f64 / elapsed.as_secs_f64(),
        peak_speed as f64 / media::PIECE_SIZE as f64
    );
    engine.shutdown(false).await;

    let reopened = Engine::start(aria, temp.path().to_path_buf(), &settings, Log::default())
        .await
        .unwrap();
    let session = reopened
        .register("tab".into(), "null".into(), source, settings.clone())
        .await
        .unwrap();
    reopened.prime(&session).await.unwrap();
    tokio::time::timeout(Duration::from_secs(2), async {
        while !reopened.snapshot().await.0[0].fully_cached {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("reopened resource must recognize cached pieces");
    assert_eq!(fixture.ranges.lock().unwrap().len(), ranges.len() + 1);
    reopened.clear().await.unwrap();
    assert_eq!(reopened.snapshot().await.0[0].cached_bytes, 0);
    assert!(!reopened.snapshot().await.0[0].fully_cached);

    reopened.release_owner("tab").await;
    let bounded = Settings {
        cache_mib: 64,
        ..settings
    };
    reopened.configure(&bounded).await.unwrap();
    let requests_before = fixture.ranges.lock().unwrap().len();
    fixture.peak.store(0, Ordering::Relaxed);
    let rolling_started = Instant::now();
    let session = reopened
        .register(
            "bounded".into(),
            "null".into(),
            session.resource.source.clone(),
            bounded.clone(),
        )
        .await
        .unwrap();
    reopened.prime(&session).await.unwrap();
    let rolling_bytes = (bounded.buffer_mib + 1) * media::PIECE_SIZE;
    tokio::time::timeout(Duration::from_secs(8), async {
        while reopened.snapshot().await.0[0].cached_bytes < rolling_bytes {
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    })
    .await
    .expect("oversized resource must fill its rolling buffer");
    let rolling_elapsed = rolling_started.elapsed();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let progress = reopened.snapshot().await.0.remove(0);
    assert_eq!(progress.cached_bytes, rolling_bytes);
    assert!(!progress.fully_cached);
    assert_eq!(
        fixture.ranges.lock().unwrap().len() - requests_before,
        1 + rolling_bytes.div_ceil(media::PIECE_SIZE) as usize
    );
    eprintln!(
        "rolling buffer: {} peak, {:.0} MiB in {rolling_elapsed:.2?}; idle after window",
        fixture.peak.load(Ordering::Relaxed),
        rolling_bytes as f64 / media::PIECE_SIZE as f64
    );
    reopened.shutdown(true).await;
    server.abort();
}

#[tokio::test]
async fn cache_evicts_least_recently_used_pieces() {
    let directory = tempdir().unwrap();
    let cache = Cache::open(directory.path().to_owned(), 8).await.unwrap();
    let first = "a".repeat(64);
    let second = "b".repeat(64);
    let third = "c".repeat(64);
    async fn add(cache: &Cache, key: &str) {
        let part = cache.new_temporary();
        tokio::fs::write(&part, b"data").await.unwrap();
        cache.commit(&part, key, 4).await.unwrap();
    }
    add(&cache, &first).await;
    tokio::time::sleep(Duration::from_millis(15)).await;
    add(&cache, &second).await;
    tokio::time::sleep(Duration::from_millis(15)).await;
    assert!(cache.read(&first, 4).await.unwrap().is_some());
    add(&cache, &third).await;
    assert_eq!(cache.total().await, 8);
    assert!(cache.read(&second, 4).await.unwrap().is_none());
    assert!(cache.read(&first, 4).await.unwrap().is_some());
}

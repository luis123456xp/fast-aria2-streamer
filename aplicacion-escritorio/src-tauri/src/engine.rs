use crate::{
    aria::Aria,
    cache::Cache,
    config::{Level, Settings, now},
    logs::Log,
    media::{self, PIECE_SIZE, Representation, Source},
};
use anyhow::{Context, Result, bail, ensure};
use bytes::Bytes;
use futures_util::{StreamExt, TryStreamExt, stream};
use reqwest::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{
        Arc, Weak,
        atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};
use tokio::{
    sync::{Mutex, RwLock, Semaphore},
    time::{Instant, sleep, sleep_until},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

const MIB: u64 = 1024 * 1024;
const SESSION_LIFE: u64 = 4 * 60 * 60;

pub struct Engine {
    pub address: SocketAddr,
    pub cancel: CancellationToken,
    pub log: Log,
    client: Client,
    aria: Arc<Aria>,
    cache: RwLock<Arc<Cache>>,
    default_cache: PathBuf,
    registry: Mutex<Registry>,
    upstream: Mutex<HashMap<String, Upstream>>,
    work: Semaphore,
}

#[derive(Default)]
struct Registry {
    sessions: HashMap<String, Arc<Session>>,
    resources: HashMap<String, Weak<Resource>>,
}

pub struct Session {
    pub token: String,
    id: String,
    pub owner: String,
    pub origin: String,
    pub resource: Arc<Resource>,
    pub cancel: CancellationToken,
    cursor: AtomicU64,
    expires: u64,
}

pub struct Resource {
    pub source: Source,
    pub representation: Representation,
    key: Arc<str>,
    cache: Arc<Cache>,
    settings: Settings,
    cancel: CancellationToken,
    connections: Semaphore,
    locks: Mutex<HashMap<u64, Weak<Mutex<()>>>>,
    active: AtomicUsize,
    loaded: AtomicU64,
    recent: Mutex<(Instant, u64, u64)>,
    paced_until: Mutex<Instant>,
    prefilling: AtomicBool,
    fill_started: AtomicBool,
}

#[derive(Clone)]
pub struct Upstream {
    pub resource: Arc<Resource>,
    pub start: u64,
    pub end: u64,
    pub timeout: Duration,
    pub cancel: CancellationToken,
    player: bool,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transfer {
    pub id: String,
    pub host: String,
    pub size: u64,
    pub buffer_bytes: u64,
    pub buffer_target: u64,
    pub cached_bytes: u64,
    pub fully_cached: bool,
    pub speed: u64,
    pub connections: usize,
    pub owner: String,
}

impl Engine {
    pub async fn cache_progress(&self, session: &Session) -> f64 {
        let resource = &session.resource;
        resource.cache.resident(&resource.key).await as f64 / resource.representation.size as f64
    }

    pub async fn start(
        aria: PathBuf,
        default_cache: PathBuf,
        settings: &Settings,
        log: Log,
    ) -> Result<Arc<Self>> {
        let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0)).await?;
        let engine = Arc::new(Self {
            address: listener.local_addr()?,
            cancel: CancellationToken::new(),
            client: Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .build()?,
            aria: Arc::new(Aria::new(aria)?),
            cache: RwLock::new(Arc::new(
                Cache::open(
                    settings.cache_root(&default_cache),
                    settings.cache_mib * MIB,
                )
                .await?,
            )),
            default_cache,
            log,
            registry: Mutex::default(),
            upstream: Mutex::default(),
            work: Semaphore::new(24),
        });
        let server = engine.clone();
        tokio::spawn(async move {
            if axum::serve(listener, crate::http::router(server.clone()))
                .with_graceful_shutdown(server.cancel.clone().cancelled_owned())
                .await
                .is_err()
            {
                server
                    .log
                    .push(Level::Error, "El servidor local se detuvo.");
            }
        });
        Ok(engine)
    }

    pub async fn configure(&self, settings: &Settings) -> Result<()> {
        let next_path = settings.cache_root(&self.default_cache);
        let mut cache = self.cache.write().await;
        if cache.root() == next_path {
            cache.resize(settings.cache_mib * MIB).await?;
        } else {
            *cache = Arc::new(Cache::open(next_path, settings.cache_mib * MIB).await?);
        }
        Ok(())
    }

    pub async fn register(
        self: &Arc<Self>,
        owner: String,
        origin: String,
        source: Source,
        settings: Settings,
    ) -> Result<Arc<Session>> {
        let limit = Duration::from_secs(settings.timeout_seconds);
        let _permit = self.work.acquire().await?;
        let representation = media::probe(&self.client, &source, limit).await?;
        ensure!(
            representation.size <= 16 * 1024 * 1024 * 1024 * 1024,
            "resource too large"
        );
        drop(_permit);
        let key = resource_key(&source, &representation);
        let mut registry = self.registry.lock().await;
        ensure!(!self.cancel.is_cancelled(), "engine stopping");
        let expired: Vec<_> = registry
            .sessions
            .values()
            .filter(|session| session.expires <= now())
            .map(|session| session.token.clone())
            .collect();
        for token in expired {
            remove(&mut registry, &token);
        }
        ensure!(registry.sessions.len() < 48, "session limit");
        let cache = self.cache.read().await.clone();
        let resource = registry
            .resources
            .get(&key)
            .and_then(Weak::upgrade)
            .filter(|resource| {
                !resource.cancel.is_cancelled() && Arc::ptr_eq(&resource.cache, &cache)
            })
            .unwrap_or_else(|| {
                Arc::new(Resource {
                    connections: Semaphore::new(settings.connections),
                    source,
                    representation,
                    key: Arc::from(key.as_str()),
                    cache,
                    settings,
                    cancel: self.cancel.child_token(),
                    locks: Mutex::default(),
                    active: AtomicUsize::new(0),
                    loaded: AtomicU64::new(0),
                    recent: Mutex::new((Instant::now(), 0, 0)),
                    paced_until: Mutex::new(Instant::now()),
                    prefilling: AtomicBool::new(false),
                    fill_started: AtomicBool::new(false),
                })
            });
        registry.resources.retain(|_, item| item.strong_count() > 0);
        registry.resources.insert(key, Arc::downgrade(&resource));
        let token = Uuid::new_v4().simple().to_string();
        let session = Arc::new(Session {
            token: token.clone(),
            id: Uuid::new_v4().simple().to_string(),
            owner,
            origin,
            resource,
            cursor: AtomicU64::new(0),
            cancel: self.cancel.child_token(),
            expires: now() + SESSION_LIFE,
        });
        registry.sessions.insert(token.clone(), session.clone());
        let engine = Arc::downgrade(self);
        let cancel = session.cancel.clone();
        tokio::spawn(async move {
            tokio::select! {
                _ = cancel.cancelled() => (),
                _ = sleep(Duration::from_secs(SESSION_LIFE)) => {
                    if let Some(engine) = engine.upgrade() {
                        engine.release(&token).await;
                    }
                }
            }
        });
        Ok(session)
    }

    pub fn playback_url(&self, session: &Session) -> String {
        format!("http://{}/media/{}", self.address, session.token)
    }

    pub async fn session(&self, token: &str) -> Option<Arc<Session>> {
        let mut registry = self.registry.lock().await;
        let session = registry.sessions.get(token)?.clone();
        if session.expires <= now() {
            remove(&mut registry, token);
            return None;
        }
        Some(session)
    }

    pub async fn session_by_id(&self, id: &str) -> Option<Arc<Session>> {
        self.registry
            .lock()
            .await
            .sessions
            .values()
            .find(|session| session.id == id)
            .cloned()
    }

    pub async fn release(&self, token: &str) {
        remove(&mut *self.registry.lock().await, token);
    }

    pub async fn release_owner(&self, owner: &str) {
        let mut registry = self.registry.lock().await;
        let tokens: Vec<_> = registry
            .sessions
            .values()
            .filter(|session| session.owner == owner)
            .map(|session| session.token.clone())
            .collect();
        for token in tokens {
            remove(&mut registry, &token);
        }
    }

    pub async fn upstream(&self, token: &str) -> Option<Upstream> {
        self.upstream.lock().await.get(token).cloned()
    }

    pub async fn upstream_response(
        self: &Arc<Self>,
        upstream: &Upstream,
    ) -> Result<reqwest::Response> {
        let resource = &upstream.resource;
        let response = tokio::select! {
            _ = upstream.cancel.cancelled() => bail!("transfer cancelled"),
            response = media::piece(&self.client, &resource.source, &resource.representation,
                upstream.start, upstream.end, upstream.timeout) => response,
        }?;
        // Once the origin accepts the player's first range, use the other
        // connections while that response is still streaming.
        if upstream.player {
            self.start_fill(resource, upstream.start / PIECE_SIZE).await;
        }
        Ok(response)
    }

    pub async fn get_piece(
        self: &Arc<Self>,
        resource: &Arc<Resource>,
        index: u64,
    ) -> Result<Bytes> {
        let data = self
            .load_piece(resource, index, true)
            .await?
            .context("missing player data")?;
        self.start_fill(resource, index).await;
        Ok(data)
    }

    async fn load_piece(
        self: &Arc<Self>,
        resource: &Arc<Resource>,
        index: u64,
        player: bool,
    ) -> Result<Option<Bytes>> {
        let engine = self.clone();
        let resource = resource.clone();
        tokio::spawn(async move { engine.download_piece(&resource, index, player).await }).await?
    }

    async fn download_piece(
        self: &Arc<Self>,
        resource: &Arc<Resource>,
        index: u64,
        player: bool,
    ) -> Result<Option<Bytes>> {
        ensure!(!resource.cancel.is_cancelled(), "resource cancelled");
        let start = index.checked_mul(PIECE_SIZE).context("invalid offset")?;
        ensure!(start < resource.representation.size, "invalid offset");
        let end = (start + PIECE_SIZE).min(resource.representation.size) - 1;
        let size = end - start + 1;
        let key = resource.piece_key(index);
        let lock = {
            let mut locks = resource.locks.lock().await;
            if locks.len() > 64 {
                locks.retain(|_, lock| lock.strong_count() > 0)
            }
            if let Some(lock) = locks.get(&index).and_then(Weak::upgrade) {
                lock
            } else {
                let lock = Arc::new(Mutex::new(()));
                locks.insert(index, Arc::downgrade(&lock));
                lock
            }
        };
        let _one_piece = tokio::select! {
            _ = resource.cancel.cancelled() => bail!("resource cancelled"),
            permit = lock.lock() => permit,
        };
        if resource.cache.track(&key, size, &resource.key).await {
            if !player {
                return Ok(None);
            }
            if let Some(data) = resource.cache.read(&key, size).await? {
                return Ok(Some(data));
            }
        }
        let (_connection, _global) = tokio::select! {
            _ = resource.cancel.cancelled() => bail!("resource cancelled"),
            permits = async { Ok::<_, anyhow::Error>((resource.connections.acquire().await?, self.work.acquire().await?)) } => permits?,
        };
        let speed = resource.settings.speed_kib.max(1);
        let paced = if resource.settings.speed_kib == 0 {
            0
        } else {
            size.div_ceil(speed * 1024) * resource.settings.connections as u64
        };
        let timeout = Duration::from_secs(resource.settings.timeout_seconds + paced.min(1200));
        for attempt in 0..=resource.settings.retries {
            ensure!(!resource.cancel.is_cancelled(), "resource cancelled");
            let token = Uuid::new_v4().simple().to_string();
            let cancel = resource.cancel.child_token();
            let part = Upstream {
                resource: resource.clone(),
                start,
                end,
                timeout,
                cancel: cancel.clone(),
                player,
            };
            self.upstream.lock().await.insert(token.clone(), part);
            let path = resource.cache.new_temporary();
            let url = format!("http://{}/piece/{token}", self.address);
            let downloaded = self
                .aria
                .download(&url, &path, timeout + Duration::from_secs(3), &cancel)
                .await;
            self.upstream.lock().await.remove(&token);
            cancel.cancel();
            let result = match downloaded {
                Ok(()) if !resource.cancel.is_cancelled() => {
                    resource.cache.commit(&path, &key, size).await
                }
                _ => Err(anyhow::anyhow!("transfer interrupted")),
            };
            if let Ok(data) = result {
                resource.cache.track(&key, size, &resource.key).await;
                return Ok(player.then_some(data));
            }
            Cache::discard_temporary(&path).await;
            if attempt < resource.settings.retries {
                self.log
                    .push(Level::Debug, "Se reintentó un segmento interrumpido.");
                tokio::select! {
                    _ = resource.cancel.cancelled() => bail!("resource cancelled"),
                    _ = sleep(Duration::from_millis(175 * (1 << attempt))) => (),
                }
            }
        }
        self.log
            .push(Level::Warn, "Un segmento no se pudo completar.");
        bail!("piece download failed")
    }

    pub async fn prime(self: &Arc<Self>, session: &Arc<Session>) -> Result<()> {
        self.get_piece(&session.resource, 0).await?;
        self.prefetch(session.resource.clone(), 1);
        Ok(())
    }

    async fn start_fill(self: &Arc<Self>, resource: &Arc<Resource>, first: u64) {
        let size = resource.representation.size;
        if resource.fill_started.load(Ordering::Acquire)
            || !resource.cache.fits(size).await
            || resource.fill_started.swap(true, Ordering::AcqRel)
        {
            return;
        }
        let engine = self.clone();
        let resource = resource.clone();
        tokio::spawn(async move {
            let pieces = size.div_ceil(PIECE_SIZE);
            // Count the first piece in the window. Its shared lock lets the
            // player's request keep the slot until it has finished.
            let indexes = std::iter::once(first).chain((0..pieces).filter(|index| *index != first));
            let _ = stream::iter(indexes.map(Ok))
                .try_for_each_concurrent(resource.settings.connections, |index| {
                    let (engine, resource) = (&engine, &resource);
                    async move {
                        ensure!(!resource.cancel.is_cancelled(), "resource cancelled");
                        ensure!(
                            resource.cache.fits(size).await,
                            "resource exceeds cache capacity"
                        );
                        engine.load_piece(resource, index, false).await?;
                        Ok(())
                    }
                })
                .await;
        });
    }

    pub fn prefetch(self: &Arc<Self>, resource: Arc<Resource>, first: u64) {
        if resource.settings.connections < 2 {
            return;
        }
        let engine = self.clone();
        tokio::spawn(async move {
            if resource.cache.fits(resource.representation.size).await
                || resource.prefilling.swap(true, Ordering::AcqRel)
            {
                return;
            }
            let end = (first + resource.settings.buffer_mib)
                .min(resource.representation.size.div_ceil(PIECE_SIZE));
            stream::iter(first..end)
                .for_each_concurrent(resource.settings.connections - 1, |index| {
                    let engine = &engine;
                    let resource = &resource;
                    async move {
                        if !resource.cancel.is_cancelled() {
                            let _ = engine.load_piece(resource, index, false).await;
                        }
                    }
                })
                .await;
            resource.prefilling.store(false, Ordering::Release);
        });
    }

    pub async fn snapshot(&self) -> (Vec<Transfer>, u64) {
        let sessions: Vec<_> = self
            .registry
            .lock()
            .await
            .sessions
            .values()
            .filter(|session| session.expires > now())
            .cloned()
            .collect();
        let mut rows = Vec::with_capacity(sessions.len());
        for session in sessions {
            let resource = &session.resource;
            let cursor = session.cursor.load(Ordering::Relaxed);
            let last = resource.representation.size.div_ceil(PIECE_SIZE);
            let first = cursor / PIECE_SIZE;
            let keys: Vec<_> = (first..(first + resource.settings.buffer_mib + 1).min(last))
                .map(|index| resource.piece_key(index))
                .collect();
            let stored = resource
                .cache
                .stored(&keys)
                .await
                .saturating_sub(cursor % PIECE_SIZE);
            let target =
                (resource.representation.size - cursor).min(resource.settings.buffer_mib * MIB);
            let cached_bytes = resource.cache.resident(&resource.key).await;
            rows.push(Transfer {
                host: resource.source.url.host_str().unwrap_or("").to_owned(),
                id: session.id.clone(),
                size: resource.representation.size,
                owner: session.owner.clone(),
                buffer_bytes: stored.min(target),
                buffer_target: target,
                cached_bytes,
                fully_cached: cached_bytes == resource.representation.size,
                speed: resource.speed().await,
                connections: resource.active.load(Ordering::Relaxed),
            });
        }
        let bytes = self.cache.read().await.total().await;
        (rows, bytes)
    }

    pub async fn clear(&self) -> Result<()> {
        self.cache.read().await.clear().await
    }

    pub async fn shutdown(&self, clean: bool) {
        self.cancel.cancel();
        self.aria.shutdown().await;
        if clean && self.clear().await.is_err() {
            self.log
                .push(Level::Warn, "Algunas piezas de caché quedaron en el disco.");
        }
    }
}

fn remove(registry: &mut Registry, token: &str) {
    if let Some(session) = registry.sessions.remove(token) {
        session.cancel.cancel();
        if !registry
            .sessions
            .values()
            .any(|item| Arc::ptr_eq(&item.resource, &session.resource))
        {
            session.resource.cancel.cancel();
        }
    }
}

fn resource_key(source: &Source, representation: &Representation) -> String {
    let mut hash = Sha256::new();
    hash.update(source.url.as_str());
    hash.update(representation.size.to_be_bytes());
    let version = representation.cache_version();
    hash.update(version);
    // With no validator use a per-process cache identity. The same source still shares active pieces.
    if version.is_empty() {
        static RUN: std::sync::OnceLock<Uuid> = std::sync::OnceLock::new();
        hash.update(RUN.get_or_init(Uuid::new_v4).as_bytes());
    }
    let mut headers: Vec<_> = source.headers.iter().collect();
    headers.sort_by_key(|(name, _)| name.as_str());
    for (name, value) in headers {
        hash.update(name.as_str());
        hash.update([0]);
        hash.update(value);
        hash.update([0]);
    }
    format!("{:x}", hash.finalize())
}

impl Resource {
    fn piece_key(&self, index: u64) -> String {
        let mut hash = Sha256::new();
        hash.update(self.key.as_bytes());
        hash.update(index.to_be_bytes());
        format!("{:x}", hash.finalize())
    }

    pub async fn count_bytes(&self, count: usize) {
        if self.settings.speed_kib > 0 {
            let mut timer = self.paced_until.lock().await;
            let end = (*timer).max(Instant::now())
                + Duration::from_secs_f64(count as f64 / (self.settings.speed_kib * 1024) as f64);
            *timer = end;
            drop(timer);
            sleep_until(end).await;
        }
        self.loaded.fetch_add(count as u64, Ordering::Relaxed);
    }

    pub fn begin_connection(self: &Arc<Self>) -> Connection {
        self.active.fetch_add(1, Ordering::Relaxed);
        Connection(self.clone())
    }

    async fn speed(&self) -> u64 {
        let loaded = self.loaded.load(Ordering::Relaxed);
        let mut recent = self.recent.lock().await;
        let elapsed = recent.0.elapsed().as_secs_f64();
        if elapsed >= 0.9 {
            *recent = (
                Instant::now(),
                loaded,
                ((loaded - recent.1) as f64 / elapsed) as u64,
            );
        }
        recent.2
    }
}

pub struct Connection(Arc<Resource>);

impl Drop for Connection {
    fn drop(&mut self) {
        self.0.active.fetch_sub(1, Ordering::Relaxed);
    }
}

impl Session {
    pub fn is_valid(&self) -> bool {
        self.expires > now()
    }
    pub fn cursor(&self, position: u64) {
        self.cursor.store(position, Ordering::Relaxed);
    }
}

pub fn packaged_aria(executable: &Path) -> PathBuf {
    let packaged = executable.with_file_name("aria2c.exe");
    if cfg!(debug_assertions) && !packaged.is_file() {
        return Path::new(env!("CARGO_MANIFEST_DIR")).join("bin/aria2c-x86_64-pc-windows-msvc.exe");
    }
    packaged
}

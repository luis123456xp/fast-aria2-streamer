use anyhow::{Result, bail};
use serde::{Deserialize, Serialize};
use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};
use url::Url;

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(default, rename_all = "camelCase")]
pub struct Settings {
    pub home: String,
    pub enabled: bool,
    pub block_popups: bool,
    pub adguard_enabled: bool,
    pub connections: usize,
    pub buffer_mib: u64,
    pub speed_kib: u64,
    pub cache_mib: u64,
    pub directory: Option<PathBuf>,
    pub auto_clean: bool,
    pub timeout_seconds: u64,
    pub retries: u32,
    pub log_level: Level,
    pub theme: Theme,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, PartialOrd)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Debug,
    #[default]
    Info,
    Warn,
    Error,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Theme {
    #[default]
    Dark,
    Light,
    System,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            home: "about:blank".into(),
            enabled: true,
            block_popups: true,
            adguard_enabled: true,
            connections: 6,
            buffer_mib: 4,
            speed_kib: 0,
            cache_mib: 1024,
            directory: None,
            auto_clean: false,
            timeout_seconds: 12,
            retries: 2,
            log_level: Level::Info,
            theme: Theme::Dark,
        }
    }
}

impl Settings {
    pub fn validate(&mut self) -> Result<()> {
        self.home = if self.home.trim().is_empty() || self.home.trim() == "about:blank" {
            "about:blank".into()
        } else {
            web_url(self.home.trim())?.into()
        };
        if !(1..=16).contains(&self.connections)
            || !(1..=64).contains(&self.buffer_mib)
            || self.speed_kib > 1024 * 1024
            || !(64..=1024 * 1024).contains(&self.cache_mib)
            || !(3..=120).contains(&self.timeout_seconds)
            || self.retries > 5
        {
            bail!("Uno de los límites está fuera del intervalo permitido.");
        }
        if let Some(directory) = &mut self.directory {
            if !directory.is_absolute() || !directory.is_dir() {
                bail!("Elige una carpeta local existente.");
            }
            if directory.to_string_lossy().starts_with(r"\\") {
                bail!("Elige una carpeta en un disco local.");
            }
        }
        Ok(())
    }

    pub fn cache_root(&self, default: &Path) -> PathBuf {
        self.directory
            .as_deref()
            .unwrap_or(default)
            .join("FastAria2-cache-v1")
    }
}

pub fn web_url(value: &str) -> Result<Url> {
    let url =
        Url::parse(value).map_err(|_| anyhow::anyhow!("Introduce una URL HTTP o HTTPS válida."))?;
    if !matches!(url.scheme(), "http" | "https")
        || url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || matches!(url.host_str(), Some("tauri.localhost" | "ipc.localhost"))
    {
        bail!("La dirección debe ser HTTP o HTTPS y no puede incluir credenciales.");
    }
    Ok(url)
}

pub fn display_url(url: &Url) -> String {
    let mut shown = url.clone();
    shown.set_query(None);
    shown.set_fragment(None);
    shown.into()
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    pub url: String,
    pub title: String,
    pub visited: u64,
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct Profile {
    pub settings: Settings,
    pub favorites: Vec<Page>,
    pub history: Vec<Page>,
    pub tabs: Vec<String>,
    pub active_index: usize,
}

impl Profile {
    pub fn load(path: &Path) -> Self {
        let mut profile: Self = std::fs::read(path)
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default();
        if profile.settings.validate().is_err() {
            profile.settings = Settings::default();
        }
        profile
    }

    pub async fn save(&self, path: &Path) -> Result<()> {
        let parent = path
            .parent()
            .ok_or_else(|| anyhow::anyhow!("Carpeta de perfil inválida."))?;
        tokio::fs::create_dir_all(parent).await?;
        let temporary = parent.join("profile.next");
        tokio::fs::write(&temporary, serde_json::to_vec(self)?).await?;
        tokio::fs::rename(temporary, path).await?;
        Ok(())
    }

    pub fn visit(&mut self, url: &Url, title: &str) {
        let url = display_url(url);
        let title = title.chars().take(160).collect::<String>();
        if let Some(current) = self.history.first_mut().filter(|page| page.url == url) {
            if !title.is_empty() {
                current.title = title;
            }
            return;
        }
        self.history.retain(|page| page.url != url);
        self.history.insert(
            0,
            Page {
                url,
                title,
                visited: now(),
            },
        );
        self.history.truncate(400);
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

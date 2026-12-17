use anyhow::{Context, Result, ensure};
use bytes::Bytes;
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::SystemTime,
};
use tokio::{fs, io::AsyncReadExt, sync::Mutex};
use uuid::Uuid;

pub struct Cache {
    root: PathBuf,
    index: Mutex<Index>,
}

struct Entry {
    size: u64,
    touched: SystemTime,
    resource: Option<Arc<str>>,
}

struct Index {
    max: u64,
    total: u64,
    entries: HashMap<String, Entry>,
    resident: HashMap<Arc<str>, u64>,
}

impl Cache {
    pub async fn open(root: PathBuf, max: u64) -> Result<Self> {
        fs::create_dir_all(&root).await?;
        ensure!(
            !fs::symlink_metadata(&root).await?.file_type().is_symlink(),
            "la carpeta de caché no puede ser un enlace"
        );
        let mut read = fs::read_dir(&root).await?;
        let mut index = Index {
            max,
            total: 0,
            entries: HashMap::new(),
            resident: HashMap::new(),
        };
        while let Some(item) = read.next_entry().await? {
            let name = item.file_name().to_string_lossy().into_owned();
            if !item.file_type().await?.is_file() {
                continue;
            }
            if let Some(key) = name.strip_suffix(".piece").filter(|key| valid_key(key)) {
                let meta = item.metadata().await?;
                if (1..=crate::media::PIECE_SIZE).contains(&meta.len()) {
                    index.total += meta.len();
                    index.entries.insert(
                        key.to_owned(),
                        Entry {
                            size: meta.len(),
                            touched: meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
                            resource: None,
                        },
                    );
                } else {
                    fs::remove_file(item.path()).await?;
                }
            } else if temporary(&name) {
                fs::remove_file(item.path()).await?;
            }
        }
        let cache = Self {
            root,
            index: Mutex::new(index),
        };
        cache.resize(max).await?;
        Ok(cache)
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn new_temporary(&self) -> PathBuf {
        self.root.join(format!("{}.part", Uuid::new_v4().simple()))
    }

    pub async fn discard_temporary(path: &Path) {
        let _ = fs::remove_file(path).await;
        let _ = fs::remove_file(path.with_extension("part.aria2")).await;
    }

    pub async fn resize(&self, max: u64) -> Result<()> {
        let mut index = self.index.lock().await;
        index.max = max;
        evict(&self.root, &mut index, 0).await
    }

    pub async fn fits(&self, size: u64) -> bool {
        self.index.lock().await.max >= size
    }

    // Older cache files carry only the piece hash. Attribute them as the
    // downloader encounters them, and update the totals on every eviction.
    pub async fn track(&self, key: &str, size: u64, resource: &Arc<str>) -> bool {
        let mut index = self.index.lock().await;
        let Some(entry) = index
            .entries
            .get_mut(key)
            .filter(|entry| entry.size == size)
        else {
            return false;
        };
        if entry.resource.is_none() {
            entry.resource = Some(resource.clone());
            *index.resident.entry(resource.clone()).or_default() += size;
        }
        true
    }

    pub async fn resident(&self, resource: &str) -> u64 {
        self.index
            .lock()
            .await
            .resident
            .get(resource)
            .copied()
            .unwrap_or(0)
    }

    pub async fn read(&self, key: &str, size: u64) -> Result<Option<Bytes>> {
        let mut index = self.index.lock().await;
        if !index
            .entries
            .get(key)
            .is_some_and(|entry| entry.size == size)
        {
            return Ok(None);
        }
        let opened = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(self.root.join(format!("{key}.piece")))
            .await;
        match opened {
            Ok(mut file) => {
                let mut data = vec![0; size as usize];
                file.read_exact(&mut data).await?;
                let touched = SystemTime::now();
                index.entries.get_mut(key).unwrap().touched = touched;
                let _ = file
                    .into_std()
                    .await
                    .set_times(std::fs::FileTimes::new().set_modified(touched));
                Ok(Some(data.into()))
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                index.remove(key);
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    pub async fn commit(&self, path: &Path, key: &str, size: u64) -> Result<Bytes> {
        ensure!(valid_key(key), "invalid piece key");
        ensure!(
            fs::metadata(path).await?.len() == size,
            "incomplete cache piece"
        );
        let data = fs::read(path).await?;
        let mut index = self.index.lock().await;
        if index
            .entries
            .get(key)
            .is_some_and(|entry| entry.size == size)
        {
            Self::discard_temporary(path).await;
            return Ok(data.into());
        }
        if index.entries.contains_key(key) {
            remove_entry(&self.root, &mut index, key).await?;
        }
        evict(&self.root, &mut index, size).await?;
        fs::rename(path, self.root.join(format!("{key}.piece"))).await?;
        index.total += size;
        index.entries.insert(
            key.to_owned(),
            Entry {
                size,
                touched: SystemTime::now(),
                resource: None,
            },
        );
        Ok(data.into())
    }

    pub async fn stored(&self, keys: &[String]) -> u64 {
        let index = self.index.lock().await;
        keys.iter()
            .map_while(|key| index.entries.get(key))
            .map(|entry| entry.size)
            .sum()
    }

    pub async fn total(&self) -> u64 {
        self.index.lock().await.total
    }

    pub async fn clear(&self) -> Result<()> {
        let mut index = self.index.lock().await;
        let keys: Vec<_> = index.entries.keys().cloned().collect();
        for key in keys {
            remove_entry(&self.root, &mut index, &key).await?;
        }
        Ok(())
    }
}

async fn evict(root: &Path, index: &mut Index, incoming: u64) -> Result<()> {
    while index.total + incoming > index.max {
        let oldest = index
            .entries
            .iter()
            .min_by_key(|(_, entry)| entry.touched)
            .map(|(key, _)| key.clone())
            .context("cache limit smaller than a piece")?;
        remove_entry(root, index, &oldest).await?;
    }
    Ok(())
}

async fn remove_entry(root: &Path, index: &mut Index, key: &str) -> Result<()> {
    if let Err(error) = fs::remove_file(root.join(format!("{key}.piece"))).await
        && error.kind() != std::io::ErrorKind::NotFound
    {
        return Err(error.into());
    }
    index.remove(key);
    Ok(())
}

impl Index {
    fn remove(&mut self, key: &str) {
        let Some(entry) = self.entries.remove(key) else {
            return;
        };
        self.total -= entry.size;
        if let Some(resource) = &entry.resource
            && let Some(resident) = self.resident.get_mut(resource)
        {
            *resident -= entry.size;
            if *resident == 0 {
                self.resident.remove(resource);
            }
        }
    }
}

fn valid_key(key: &str) -> bool {
    key.len() == 64 && key.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn temporary(name: &str) -> bool {
    name.strip_suffix(".part")
        .or_else(|| name.strip_suffix(".part.aria2"))
        .is_some_and(|id| id.len() == 32 && id.bytes().all(|byte| byte.is_ascii_hexdigit()))
}

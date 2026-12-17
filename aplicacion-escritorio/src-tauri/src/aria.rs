use anyhow::{Context, Result, bail, ensure};
use reqwest::Client;
use serde_json::{Value, json};
use std::{
    io,
    net::Ipv4Addr,
    path::{Path, PathBuf},
    process::Stdio,
    time::Duration,
};
use tokio::{
    process::{Child, Command},
    sync::Mutex,
    time::{Instant, sleep},
};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;
#[cfg(windows)]
use windows::{
    Win32::{
        Foundation::{CloseHandle, HANDLE},
        System::JobObjects::{
            AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
            JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            SetInformationJobObject,
        },
    },
    core::PCWSTR,
};

#[derive(Clone)]
struct Rpc {
    url: String,
    secret: String,
}

struct Daemon {
    child: Child,
    rpc: Rpc,
    #[cfg(windows)]
    _job: Job,
}

#[cfg(windows)]
struct Job(isize);

#[cfg(windows)]
impl Job {
    fn attach(child: &Child) -> Result<Self> {
        let job = unsafe { CreateJobObjectW(None, PCWSTR::null()) }?;
        let owned = Self(job.0 as isize);
        let mut limits = JOBOBJECT_EXTENDED_LIMIT_INFORMATION::default();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of_val(&limits) as u32,
            )?;
            let process = child
                .raw_handle()
                .context("sidecar has no process handle")?;
            AssignProcessToJobObject(job, HANDLE(process))?;
        }
        Ok(owned)
    }
}

#[cfg(windows)]
impl Drop for Job {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(HANDLE(self.0 as *mut _)) };
    }
}

pub struct Aria {
    path: PathBuf,
    client: Client,
    daemon: Mutex<Option<Daemon>>,
    stop: CancellationToken,
}

impl Aria {
    pub fn new(path: PathBuf) -> Result<Self> {
        let client = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(2))
            .build()?;
        Ok(Self {
            path,
            client,
            daemon: Mutex::new(None),
            stop: CancellationToken::new(),
        })
    }

    async fn rpc(&self, rpc: &Rpc, method: &str, mut params: Vec<Value>) -> Result<Value> {
        params.insert(0, json!(format!("token:{}", rpc.secret)));
        let result: Value = self
            .client
            .post(&rpc.url)
            .json(&json!({
                "jsonrpc": "2.0", "id": 1, "method": method, "params": params
            }))
            .send()
            .await?
            .error_for_status()?
            .json()
            .await?;
        result.get("result").cloned().context("aria2 RPC failed")
    }

    async fn ensure_running(&self) -> Result<Rpc> {
        let mut slot = self.daemon.lock().await;
        ensure!(!self.stop.is_cancelled(), "application stopping");
        if let Some(daemon) = slot.as_mut()
            && daemon.child.try_wait()?.is_none()
            && self
                .rpc(&daemon.rpc, "aria2.getVersion", vec![])
                .await
                .is_ok()
        {
            return Ok(daemon.rpc.clone());
        }
        if let Some(mut daemon) = slot.take() {
            let _ = daemon.child.kill().await;
        }

        for _ in 0..3 {
            let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
            let port = listener.local_addr()?.port();
            drop(listener);
            let secret = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
            let rpc = Rpc {
                url: format!("http://127.0.0.1:{port}/jsonrpc"),
                secret,
            };
            let mut command = Command::new(&self.path);
            command
                .args([
                    "--no-conf=true",
                    "--enable-rpc=true",
                    "--rpc-listen-all=false",
                    "--rpc-allow-origin-all=false",
                    "--enable-dht=false",
                    "--enable-dht6=false",
                    "--disable-ipv6=true",
                    "--enable-peer-exchange=false",
                    "--follow-torrent=false",
                    "--follow-metalink=false",
                    "--auto-save-interval=0",
                    "--file-allocation=none",
                    "--max-concurrent-downloads=24",
                    "--max-download-result=128",
                    "--quiet=true",
                    "--allow-overwrite=true",
                    "--auto-file-renaming=false",
                    "--http-proxy=",
                    "--https-proxy=",
                    "--all-proxy=",
                    &format!("--rpc-listen-port={port}"),
                    &format!("--rpc-secret={}", rpc.secret),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .kill_on_drop(true);
            #[cfg(windows)]
            command.creation_flags(0x0800_0000);
            let mut child = command.spawn().context("could not start packaged aria2")?;
            #[cfg(windows)]
            let job = Job::attach(&child)?;
            for _ in 0..20 {
                if child.try_wait()?.is_some() || self.stop.is_cancelled() {
                    break;
                }
                if self.rpc(&rpc, "aria2.getVersion", vec![]).await.is_ok() {
                    *slot = Some(Daemon {
                        child,
                        rpc: rpc.clone(),
                        #[cfg(windows)]
                        _job: job,
                    });
                    return Ok(rpc);
                }
                sleep(Duration::from_millis(100)).await;
            }
            let _ = child.kill().await;
        }
        bail!("no loopback port available for aria2")
    }

    pub async fn download(
        &self,
        url: &str,
        output: &Path,
        timeout: Duration,
        cancel: &CancellationToken,
    ) -> Result<()> {
        let rpc = self.ensure_running().await?;
        let path = output
            .parent()
            .and_then(Path::to_str)
            .context("invalid cache path")?;
        let file = output
            .file_name()
            .and_then(|name| name.to_str())
            .context("invalid cache name")?;
        let transfer = Uuid::new_v4().simple().to_string();
        let gid = &transfer[..16];
        let seconds = timeout.as_secs().min(600).to_string();
        let options = json!({
            "gid": gid, "dir": path, "out": file,
            "split": "1", "max-connection-per-server": "1", "max-tries": "1",
            "connect-timeout": "5", "timeout": seconds, "continue": "false",
        });
        let start = self
            .rpc(&rpc, "aria2.addUri", vec![json!([url]), options])
            .await;
        let result = match start {
            Ok(_) => {
                let wait = async {
                    let until = Instant::now() + timeout;
                    loop {
                        ensure!(Instant::now() < until, "aria2 transfer timed out");
                        let status = self
                            .rpc(
                                &rpc,
                                "aria2.tellStatus",
                                vec![json!(gid), json!(["status"])],
                            )
                            .await?;
                        match status["status"].as_str() {
                            Some("complete") => return Ok(()),
                            Some("error" | "removed") => bail!("aria2 piece failed"),
                            _ => sleep(Duration::from_millis(75)).await,
                        }
                    }
                };
                tokio::select! {
                    _ = cancel.cancelled() => Err(io::Error::from(io::ErrorKind::Interrupted).into()),
                    _ = self.stop.cancelled() => Err(io::Error::from(io::ErrorKind::Interrupted).into()),
                    status = wait => status,
                }
            }
            Err(error) => Err(error),
        };
        if result.is_err() {
            let _ = self.rpc(&rpc, "aria2.forceRemove", vec![json!(gid)]).await;
        }
        let _ = self
            .rpc(&rpc, "aria2.removeDownloadResult", vec![json!(gid)])
            .await;
        result
    }

    pub async fn shutdown(&self) {
        self.stop.cancel();
        if let Some(mut daemon) = self.daemon.lock().await.take() {
            let _ = self.rpc(&daemon.rpc, "aria2.forceShutdown", vec![]).await;
            if tokio::time::timeout(Duration::from_secs(2), daemon.child.wait())
                .await
                .is_err()
            {
                let _ = daemon.child.kill().await;
            }
        }
    }
}

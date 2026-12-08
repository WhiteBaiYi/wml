use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::stream::{self, StreamExt};
use reqwest::Client;
use sha1::{Digest, Sha1};
use sha2::{Sha256, Sha512};
use tokio::fs;
use tokio::io::AsyncWriteExt;
use tracing::{debug, warn};

use crate::error::{Result, WmlError};
use crate::events::{format_bytes, format_speed, next_task_id, CoreEvent, EventSink};

#[derive(Debug, Clone)]
pub enum Checksum {
    Sha1(String),
    Sha256(String),
    Sha512(String),
}

impl Checksum {
    pub fn expected(&self) -> &str {
        match self {
            Self::Sha1(s) | Self::Sha256(s) | Self::Sha512(s) => s,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DownloadTask {
    /// Primary and optional fallback URLs tried in order.
    pub urls: Vec<String>,
    pub dest: PathBuf,
    pub checksum: Option<Checksum>,
    pub label: String,
}

#[derive(Debug, Clone, Copy)]
pub struct FileDownloadStats {
    pub downloaded: bool,
    pub bytes: u64,
    pub elapsed: Duration,
}

#[derive(Debug, Clone, Copy)]
pub struct BatchDownloadStats {
    pub total: usize,
    pub downloaded: usize,
    pub cached: usize,
    pub downloaded_bytes: u64,
    pub elapsed: Duration,
}

impl BatchDownloadStats {
    pub fn to_params(&self, category: &str) -> std::collections::BTreeMap<String, String> {
        let mut map = std::collections::BTreeMap::new();
        map.insert("category".into(), category.to_string());
        map.insert("total".into(), self.total.to_string());
        map.insert("downloaded".into(), self.downloaded.to_string());
        map.insert("cached".into(), self.cached.to_string());
        map.insert("bytes".into(), format_bytes(self.downloaded_bytes));
        map.insert(
            "speed".into(),
            format_speed(self.downloaded_bytes, self.elapsed),
        );
        map
    }
}

#[derive(Clone)]
pub struct Downloader {
    client: Client,
    max_retries: usize,
    concurrency: usize,
}

impl Downloader {
    pub fn new(concurrency: usize) -> Result<Self> {
        let client = Client::builder()
            .user_agent(format!("wml/{}", env!("CARGO_PKG_VERSION")))
            .connect_timeout(Duration::from_secs(15))
            .timeout(Duration::from_secs(180))
            .pool_max_idle_per_host(concurrency.max(4))
            .build()
            .map_err(|e| WmlError::Network {
                url: "http-client".into(),
                message: e.to_string(),
            })?;

        Ok(Self {
            client,
            max_retries: 3,
            concurrency: concurrency.clamp(1, 64),
        })
    }

    pub async fn get_text(&self, url: &str) -> Result<String> {
        let bytes = self.get_bytes(url).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub async fn get_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T> {
        let text = self.get_text(url).await?;
        serde_json::from_str(&text).map_err(|e| WmlError::json(format!("GET {url}"), e))
    }

    pub async fn get_json_query<Q: serde::Serialize + ?Sized, T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        query: &Q,
    ) -> Result<T> {
        let mut last_err = None;
        for attempt in 1..=self.max_retries {
            match self.client.get(url).query(query).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if !status.is_success() {
                        last_err = Some(WmlError::HttpStatus {
                            url: url.to_string(),
                            status: status.as_u16(),
                        });
                    } else {
                        match resp.text().await {
                            Ok(text) => {
                                return serde_json::from_str(&text)
                                    .map_err(|e| WmlError::json(format!("GET {url}"), e));
                            }
                            Err(e) => {
                                last_err = Some(WmlError::Network {
                                    url: url.to_string(),
                                    message: e.to_string(),
                                });
                            }
                        }
                    }
                }
                Err(e) => {
                    last_err = Some(WmlError::Network {
                        url: url.to_string(),
                        message: e.to_string(),
                    });
                }
            }
            if attempt < self.max_retries {
                let backoff = Duration::from_millis(400 * (1u64 << (attempt - 1)));
                tokio::time::sleep(backoff).await;
            }
        }
        Err(last_err.unwrap_or_else(|| WmlError::Network {
            url: url.to_string(),
            message: "request failed".into(),
        }))
    }

    pub async fn post_json<B: serde::Serialize + ?Sized, T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        body: &B,
    ) -> Result<T> {
        let mut last_err = None;
        for attempt in 1..=self.max_retries {
            match self.client.post(url).json(body).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if !status.is_success() {
                        last_err = Some(WmlError::HttpStatus {
                            url: url.to_string(),
                            status: status.as_u16(),
                        });
                    } else {
                        match resp.text().await {
                            Ok(text) => {
                                return serde_json::from_str(&text)
                                    .map_err(|e| WmlError::json(format!("POST {url}"), e));
                            }
                            Err(e) => {
                                last_err = Some(WmlError::Network {
                                    url: url.to_string(),
                                    message: e.to_string(),
                                });
                            }
                        }
                    }
                }
                Err(e) => {
                    last_err = Some(WmlError::Network {
                        url: url.to_string(),
                        message: e.to_string(),
                    });
                }
            }
            if attempt < self.max_retries {
                let backoff = Duration::from_millis(400 * (1u64 << (attempt - 1)));
                tokio::time::sleep(backoff).await;
            }
        }
        Err(last_err.unwrap_or_else(|| WmlError::Network {
            url: url.to_string(),
            message: "request failed".into(),
        }))
    }

    pub async fn get_bytes(&self, url: &str) -> Result<Vec<u8>> {
        let mut last_err = None;
        for attempt in 1..=self.max_retries {
            match self.client.get(url).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if !status.is_success() {
                        last_err = Some(WmlError::HttpStatus {
                            url: url.to_string(),
                            status: status.as_u16(),
                        });
                    } else {
                        match resp.bytes().await {
                            Ok(b) => return Ok(b.to_vec()),
                            Err(e) => {
                                last_err = Some(WmlError::Network {
                                    url: url.to_string(),
                                    message: e.to_string(),
                                });
                            }
                        }
                    }
                }
                Err(e) => {
                    last_err = Some(WmlError::Network {
                        url: url.to_string(),
                        message: e.to_string(),
                    });
                }
            }
            if attempt < self.max_retries {
                let backoff = Duration::from_millis(400 * (1u64 << (attempt - 1)));
                debug!(%url, attempt, "retrying HTTP GET after {:?}", backoff);
                tokio::time::sleep(backoff).await;
            }
        }
        Err(last_err.unwrap_or_else(|| WmlError::Network {
            url: url.to_string(),
            message: "request failed".into(),
        }))
    }

    /// Downloads a single file quietly without a dedicated byte progress bar.
    pub async fn download_file(&self, task: &DownloadTask) -> Result<FileDownloadStats> {
        self.download_file_inner(task, None).await
    }

    /// Downloads a single large file with live byte-level progress events.
    pub async fn download_file_with_progress(
        &self,
        task: &DownloadTask,
        sink: &dyn EventSink,
    ) -> Result<FileDownloadStats> {
        self.download_file_inner(task, Some(sink)).await
    }

    async fn download_file_inner(
        &self,
        task: &DownloadTask,
        sink: Option<&dyn EventSink>,
    ) -> Result<FileDownloadStats> {
        let started = Instant::now();
        if task.dest.is_file() {
            let existing_size = fs::metadata(&task.dest).await.map(|m| m.len()).unwrap_or(0);
            match &task.checksum {
                Some(cs) => {
                    if verify_file_checksum(&task.dest, cs).await? {
                        debug!(path = %task.dest.display(), "verified existing cached file");
                        return Ok(FileDownloadStats {
                            downloaded: false,
                            bytes: existing_size,
                            elapsed: started.elapsed(),
                        });
                    }
                    warn!(path = %task.dest.display(), "existing file checksum mismatch; re-downloading");
                }
                None if existing_size > 0 => {
                    return Ok(FileDownloadStats {
                        downloaded: false,
                        bytes: existing_size,
                        elapsed: started.elapsed(),
                    });
                }
                None => {}
            }
        }

        if let Some(parent) = task.dest.parent() {
            fs::create_dir_all(parent)
                .await
                .map_err(|e| WmlError::io_path(parent, e))?;
        }

        let mut last_err = None;
        for url in &task.urls {
            for attempt in 1..=self.max_retries {
                match self
                    .download_once(url, &task.dest, task.checksum.as_ref(), &task.label, sink)
                    .await
                {
                    Ok(bytes) => {
                        return Ok(FileDownloadStats {
                            downloaded: true,
                            bytes,
                            elapsed: started.elapsed(),
                        });
                    }
                    Err(e) => {
                        debug!(%url, attempt, error = %e, "download attempt failed");
                        last_err = Some(e);
                        if attempt < self.max_retries {
                            let backoff = Duration::from_millis(400 * (1u64 << (attempt - 1)));
                            tokio::time::sleep(backoff).await;
                        }
                    }
                }
            }
        }

        Err(last_err.unwrap_or_else(|| WmlError::Network {
            url: task.urls.first().cloned().unwrap_or_default(),
            message: "no download URLs provided".into(),
        }))
    }

    async fn download_once(
        &self,
        url: &str,
        dest: &Path,
        checksum: Option<&Checksum>,
        label: &str,
        sink: Option<&dyn EventSink>,
    ) -> Result<u64> {
        let resp = self
            .client
            .get(url)
            .send()
            .await
            .map_err(|e| WmlError::Network {
                url: url.to_string(),
                message: e.to_string(),
            })?;

        let status = resp.status();
        if !status.is_success() {
            return Err(WmlError::HttpStatus {
                url: url.to_string(),
                status: status.as_u16(),
            });
        }

        let total_bytes = resp.content_length();
        let progress_id = sink.map(|s| {
            let id = next_task_id();
            s.emit(CoreEvent::TransferProgress {
                task_id: id,
                label: label.to_string(),
                downloaded_bytes: 0,
                total_bytes,
                finished: false,
            });
            id
        });

        let part_path = part_file_path(dest);
        let mut file = fs::File::create(&part_path)
            .await
            .map_err(|e| WmlError::io_path(&part_path, e))?;

        let mut sha1 = Sha1::new();
        let mut sha256 = Sha256::new();
        let mut sha512 = Sha512::new();
        let mut written: u64 = 0;

        let mut stream = resp.bytes_stream();
        while let Some(chunk_res) = stream.next().await {
            let chunk = match chunk_res {
                Ok(c) => c,
                Err(e) => {
                    if let (Some(s), Some(id)) = (sink, progress_id) {
                        s.emit(CoreEvent::TransferProgress {
                            task_id: id,
                            label: label.to_string(),
                            downloaded_bytes: written,
                            total_bytes,
                            finished: true,
                        });
                    }
                    return Err(WmlError::Network {
                        url: url.to_string(),
                        message: e.to_string(),
                    });
                }
            };
            match checksum {
                Some(Checksum::Sha1(_)) => sha1.update(&chunk),
                Some(Checksum::Sha256(_)) => sha256.update(&chunk),
                Some(Checksum::Sha512(_)) => sha512.update(&chunk),
                None => {}
            }
            file.write_all(&chunk)
                .await
                .map_err(|e| WmlError::io_path(&part_path, e))?;
            written += chunk.len() as u64;
            if let (Some(s), Some(id)) = (sink, progress_id) {
                s.emit(CoreEvent::TransferProgress {
                    task_id: id,
                    label: label.to_string(),
                    downloaded_bytes: written,
                    total_bytes,
                    finished: false,
                });
            }
        }

        file.flush()
            .await
            .map_err(|e| WmlError::io_path(&part_path, e))?;
        drop(file);

        if let (Some(s), Some(id)) = (sink, progress_id) {
            s.emit(CoreEvent::TransferProgress {
                task_id: id,
                label: label.to_string(),
                downloaded_bytes: written,
                total_bytes,
                finished: true,
            });
        }

        if let Some(cs) = checksum {
            let actual = match cs {
                Checksum::Sha1(_) => hex_encode(&sha1.finalize()),
                Checksum::Sha256(_) => hex_encode(&sha256.finalize()),
                Checksum::Sha512(_) => hex_encode(&sha512.finalize()),
            };
            let expected = cs.expected().to_ascii_lowercase();
            if actual != expected {
                let _ = fs::remove_file(&part_path).await;
                return Err(WmlError::ChecksumMismatch {
                    path: dest.to_path_buf(),
                    expected,
                    actual,
                });
            }
        }

        if dest.exists() {
            let _ = fs::remove_file(dest).await;
        }
        fs::rename(&part_path, dest)
            .await
            .map_err(|e| WmlError::io_path(dest, e))?;

        Ok(written)
    }

    /// Downloads many files concurrently, emitting structured batch progress events.
    pub async fn download_many(
        &self,
        title: &str,
        tasks: Vec<DownloadTask>,
        sink: &dyn EventSink,
    ) -> Result<BatchDownloadStats> {
        let total = tasks.len();
        let started = Instant::now();
        if total == 0 {
            return Ok(BatchDownloadStats {
                total: 0,
                downloaded: 0,
                cached: 0,
                downloaded_bytes: 0,
                elapsed: Duration::ZERO,
            });
        }

        let batch_id = next_task_id();
        let batch_code = title.to_string();
        sink.emit(CoreEvent::BatchProgress {
            task_id: batch_id,
            code: batch_code.clone(),
            completed: 0,
            total,
            downloaded_bytes: 0,
            current_label: String::new(),
            cached: false,
            finished: false,
        });

        let completed_count = Arc::new(AtomicUsize::new(0));
        let downloaded_count = Arc::new(AtomicUsize::new(0));
        let cached_count = Arc::new(AtomicUsize::new(0));
        let downloaded_bytes = Arc::new(AtomicU64::new(0));
        let mut failures: Vec<(String, WmlError)> = Vec::new();

        let mut results = stream::iter(tasks.into_iter().map(|task| {
            let dl = self.clone();
            let completed_count = completed_count.clone();
            let downloaded_count = downloaded_count.clone();
            let cached_count = cached_count.clone();
            let downloaded_bytes = downloaded_bytes.clone();
            let batch_code = batch_code.clone();
            async move {
                let label = task.label.clone();
                let res = dl.download_file(&task).await;
                let cached = match &res {
                    Ok(stats) => {
                        if stats.downloaded {
                            downloaded_count.fetch_add(1, Ordering::Relaxed);
                            downloaded_bytes.fetch_add(stats.bytes, Ordering::Relaxed);
                            false
                        } else {
                            cached_count.fetch_add(1, Ordering::Relaxed);
                            true
                        }
                    }
                    Err(_) => false,
                };
                let completed = completed_count.fetch_add(1, Ordering::Relaxed) + 1;
                let bytes_so_far = downloaded_bytes.load(Ordering::Relaxed);
                sink.emit(CoreEvent::BatchProgress {
                    task_id: batch_id,
                    code: batch_code,
                    completed,
                    total,
                    downloaded_bytes: bytes_so_far,
                    current_label: label.clone(),
                    cached,
                    finished: false,
                });
                (label, res)
            }
        }))
        .buffer_unordered(self.concurrency);

        while let Some((label, res)) = results.next().await {
            if let Err(e) = res {
                warn!(%label, error = %e, "failed to download item");
                failures.push((label, e));
            }
        }

        drop(results);

        sink.emit(CoreEvent::BatchProgress {
            task_id: batch_id,
            code: batch_code,
            completed: completed_count.load(Ordering::Relaxed),
            total,
            downloaded_bytes: downloaded_bytes.load(Ordering::Relaxed),
            current_label: String::new(),
            cached: false,
            finished: true,
        });

        if let Some((first_label, first_err)) = failures.into_iter().next() {
            return Err(WmlError::Network {
                url: first_label,
                message: format!("download batch failed: {first_err}"),
            });
        }

        Ok(BatchDownloadStats {
            total,
            downloaded: downloaded_count.load(Ordering::Relaxed),
            cached: cached_count.load(Ordering::Relaxed),
            downloaded_bytes: downloaded_bytes.load(Ordering::Relaxed),
            elapsed: started.elapsed(),
        })
    }
}

fn part_file_path(dest: &Path) -> PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

pub async fn verify_file_checksum(path: &Path, checksum: &Checksum) -> Result<bool> {
    let bytes = fs::read(path)
        .await
        .map_err(|e| WmlError::io_path(path, e))?;
    let actual = match checksum {
        Checksum::Sha1(_) => {
            let mut h = Sha1::new();
            h.update(&bytes);
            hex_encode(&h.finalize())
        }
        Checksum::Sha256(_) => {
            let mut h = Sha256::new();
            h.update(&bytes);
            hex_encode(&h.finalize())
        }
        Checksum::Sha512(_) => {
            let mut h = Sha512::new();
            h.update(&bytes);
            hex_encode(&h.finalize())
        }
    };
    Ok(actual == checksum.expected().to_ascii_lowercase())
}

pub fn sha1_hex_sync(path: &Path) -> Result<String> {
    let bytes = std::fs::read(path).map_err(|e| WmlError::io_path(path, e))?;
    let mut h = Sha1::new();
    h.update(&bytes);
    Ok(hex_encode(&h.finalize()))
}

pub fn hex_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

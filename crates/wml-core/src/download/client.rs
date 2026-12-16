use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use futures_util::stream::{self, StreamExt};
use reqwest::header::{ACCEPT_RANGES, RANGE};
use reqwest::{Client, StatusCode};
use sha1::{Digest, Sha1};
use sha2::{Sha256, Sha512};
use tokio::fs::{self, OpenOptions};
use tokio::io::AsyncWriteExt;
use tracing::{debug, warn};

use crate::error::{Result, WmlError};
use crate::events::{
    format_bytes, format_speed, next_task_id, CoreEvent, CoreNotice, DownloadFailureDetail,
    EventSink,
};
use crate::protocol::CoreError;

const DEFAULT_SPEED_WINDOW: Duration = Duration::from_secs(5);
const PROGRESS_EMIT_INTERVAL: Duration = Duration::from_millis(80);

/// Tunable reliability and concurrency settings for [`Downloader`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DownloadConfig {
    pub concurrency: usize,
    pub connect_timeout_secs: u64,
    pub read_timeout_secs: u64,
    pub max_retries: usize,
}

impl Default for DownloadConfig {
    fn default() -> Self {
        Self {
            concurrency: 12,
            connect_timeout_secs: 15,
            read_timeout_secs: 30,
            max_retries: 3,
        }
    }
}

impl DownloadConfig {
    pub fn normalized(self) -> Self {
        Self {
            concurrency: self.concurrency.clamp(1, 64),
            connect_timeout_secs: self.connect_timeout_secs.clamp(1, 300),
            read_timeout_secs: self.read_timeout_secs.clamp(1, 600),
            max_retries: self.max_retries.clamp(1, 10),
        }
    }
}

/// Sliding-window throughput estimator used to compute smoothed byte/sec speed and ETA.
#[derive(Debug, Clone)]
pub struct SlidingSpeedEstimator {
    window: Duration,
    started_at: Instant,
    samples: VecDeque<(Instant, u64)>,
    window_bytes: u64,
}

impl SlidingSpeedEstimator {
    pub fn new(window: Duration) -> Self {
        Self::new_at(window, Instant::now())
    }

    pub fn new_at(window: Duration, started_at: Instant) -> Self {
        Self {
            window: window.max(Duration::from_millis(250)),
            started_at,
            samples: VecDeque::new(),
            window_bytes: 0,
        }
    }

    pub fn record(&mut self, bytes: u64) {
        self.record_at(Instant::now(), bytes);
    }

    pub fn record_at(&mut self, now: Instant, bytes: u64) {
        self.prune_at(now);
        if bytes > 0 {
            self.samples.push_back((now, bytes));
            self.window_bytes = self.window_bytes.saturating_add(bytes);
        }
    }

    pub fn speed_bps(&mut self) -> u64 {
        self.speed_bps_at(Instant::now())
    }

    pub fn speed_bps_at(&mut self, now: Instant) -> u64 {
        self.prune_at(now);
        if self.window_bytes == 0 {
            return 0;
        }
        let elapsed = now.saturating_duration_since(self.started_at);
        let span = if elapsed >= self.window {
            self.window
        } else {
            elapsed.max(Duration::from_millis(100))
        };
        ((self.window_bytes as f64) / span.as_secs_f64()).round() as u64
    }

    pub fn eta_secs(&mut self, completed_bytes: u64, total_bytes: u64) -> Option<u64> {
        self.eta_secs_at(Instant::now(), completed_bytes, total_bytes)
    }

    pub fn eta_secs_at(
        &mut self,
        now: Instant,
        completed_bytes: u64,
        total_bytes: u64,
    ) -> Option<u64> {
        if completed_bytes >= total_bytes {
            return Some(0);
        }
        let speed = self.speed_bps_at(now);
        if speed == 0 {
            return None;
        }
        let remaining = total_bytes - completed_bytes;
        Some(((remaining as f64) / (speed as f64)).ceil() as u64)
    }

    fn prune_at(&mut self, now: Instant) {
        while let Some(&(ts, bytes)) = self.samples.front() {
            if now.saturating_duration_since(ts) >= self.window {
                self.samples.pop_front();
                self.window_bytes = self.window_bytes.saturating_sub(bytes);
            } else {
                break;
            }
        }
    }
}

/// Allocates stable worker slot indices `0..capacity` so active downloads replace finished ones in place.
struct SlotPool {
    free: Mutex<VecDeque<usize>>,
}

impl SlotPool {
    fn new(capacity: usize) -> Self {
        Self {
            free: Mutex::new((0..capacity.max(1)).collect()),
        }
    }

    fn acquire(&self) -> usize {
        let mut guard = self.free.lock().unwrap_or_else(|e| e.into_inner());
        guard.pop_front().unwrap_or(0)
    }

    fn release(&self, slot: usize) {
        let mut guard = self.free.lock().unwrap_or_else(|e| e.into_inner());
        let pos = guard.iter().position(|&s| s > slot).unwrap_or(guard.len());
        guard.insert(pos, slot);
    }
}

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
    /// Optional known file size in bytes (from asset index, version manifest, Modrinth metadata, etc.).
    pub expected_size: Option<u64>,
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

/// Shared state for a batch download so workers report byte-level progress and live ETA.
struct BatchRuntime {
    batch_id: u64,
    total_items: usize,
    completed_items: AtomicUsize,
    downloaded_items: AtomicUsize,
    cached_items: AtomicUsize,
    failed_items: AtomicUsize,
    retrying_items: AtomicUsize,
    network_bytes: AtomicU64,
    progress_bytes: AtomicU64,
    total_bytes_known: AtomicU64,
    unknown_size_count: AtomicUsize,
    speed: Mutex<SlidingSpeedEstimator>,
    last_emit: Mutex<Instant>,
}

impl BatchRuntime {
    fn new(batch_id: u64, tasks: &[DownloadTask]) -> Self {
        let mut known_sum = 0u64;
        let mut unknown = 0usize;
        for t in tasks {
            match t.expected_size {
                Some(sz) => known_sum = known_sum.saturating_add(sz),
                None => unknown += 1,
            }
        }
        Self {
            batch_id,
            total_items: tasks.len(),
            completed_items: AtomicUsize::new(0),
            downloaded_items: AtomicUsize::new(0),
            cached_items: AtomicUsize::new(0),
            failed_items: AtomicUsize::new(0),
            retrying_items: AtomicUsize::new(0),
            network_bytes: AtomicU64::new(0),
            progress_bytes: AtomicU64::new(0),
            total_bytes_known: AtomicU64::new(known_sum),
            unknown_size_count: AtomicUsize::new(unknown),
            speed: Mutex::new(SlidingSpeedEstimator::new(DEFAULT_SPEED_WINDOW)),
            last_emit: Mutex::new(Instant::now() - PROGRESS_EMIT_INTERVAL),
        }
    }

    fn known_total_bytes(&self) -> Option<u64> {
        if self.unknown_size_count.load(Ordering::Relaxed) == 0 {
            Some(self.total_bytes_known.load(Ordering::Relaxed))
        } else {
            None
        }
    }

    fn resolve_unknown_size(&self, actual_size: u64) {
        self.total_bytes_known
            .fetch_add(actual_size, Ordering::Relaxed);
        let _ = self
            .unknown_size_count
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                cur.checked_sub(1)
            });
    }

    fn adjust_expected_size(&self, expected: u64, actual: u64) {
        if actual > expected {
            self.total_bytes_known
                .fetch_add(actual - expected, Ordering::Relaxed);
        } else if expected > actual {
            self.total_bytes_known
                .fetch_sub(expected - actual, Ordering::Relaxed);
        }
    }

    fn record_network_chunk(&self, bytes: u64) {
        if bytes == 0 {
            return;
        }
        self.network_bytes.fetch_add(bytes, Ordering::Relaxed);
        self.progress_bytes.fetch_add(bytes, Ordering::Relaxed);
        let mut estimator = self.speed.lock().unwrap_or_else(|e| e.into_inner());
        estimator.record(bytes);
    }

    fn rollback_progress_bytes(&self, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let _ = self
            .progress_bytes
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                Some(cur.saturating_sub(bytes))
            });
    }

    fn emit_progress(&self, sink: &dyn EventSink, force: bool) {
        let now = Instant::now();
        if !force {
            let mut last = self.last_emit.lock().unwrap_or_else(|e| e.into_inner());
            if now.saturating_duration_since(*last) < PROGRESS_EMIT_INTERVAL {
                return;
            }
            *last = now;
        } else {
            let mut last = self.last_emit.lock().unwrap_or_else(|e| e.into_inner());
            *last = now;
        }

        let completed_items = self.completed_items.load(Ordering::Relaxed);
        let downloaded_bytes = self.progress_bytes.load(Ordering::Relaxed);
        let total_bytes = self.known_total_bytes();
        let (speed_bps, eta_secs) = {
            let mut estimator = self.speed.lock().unwrap_or_else(|e| e.into_inner());
            let speed = estimator.speed_bps_at(now);
            let eta = total_bytes.and_then(|tot| estimator.eta_secs_at(now, downloaded_bytes, tot));
            (speed, eta)
        };

        sink.emit(CoreEvent::BatchProgress {
            batch_id: self.batch_id,
            completed_items,
            total_items: self.total_items,
            downloaded_bytes,
            total_bytes,
            speed_bps,
            eta_secs,
            failed_items: self.failed_items.load(Ordering::Relaxed),
            retrying_items: self.retrying_items.load(Ordering::Relaxed),
        });
    }
}

struct BatchSlotContext<'a> {
    runtime: Arc<BatchRuntime>,
    slot: usize,
    sink: &'a dyn EventSink,
}

struct FileRunError {
    url: String,
    attempts: u32,
    error: WmlError,
}

#[derive(Clone)]
pub struct Downloader {
    /// Used for short JSON/API metadata requests (has an overall request timeout).
    metadata_client: Client,
    /// Used for streaming file downloads (connect + idle read timeout ONLY, never a short total timeout).
    stream_client: Client,
    config: DownloadConfig,
    retry_base_ms: u64,
}

impl Downloader {
    pub fn new(concurrency: usize) -> Result<Self> {
        Self::with_config(DownloadConfig {
            concurrency,
            ..DownloadConfig::default()
        })
    }

    pub fn with_config(config: DownloadConfig) -> Result<Self> {
        let cfg = config.normalized();
        let user_agent = format!("wml/{}", env!("CARGO_PKG_VERSION"));
        let connect_timeout = Duration::from_secs(cfg.connect_timeout_secs);
        let read_timeout = Duration::from_secs(cfg.read_timeout_secs);
        let pool_idle = cfg.concurrency.clamp(4, 32);

        let metadata_client = Client::builder()
            .user_agent(&user_agent)
            .connect_timeout(connect_timeout)
            .read_timeout(read_timeout)
            .timeout(connect_timeout + read_timeout)
            .tcp_keepalive(Duration::from_secs(30))
            .pool_max_idle_per_host(pool_idle)
            .build()
            .map_err(|e| WmlError::Network {
                url: "http-metadata-client".into(),
                message: e.to_string(),
            })?;

        // Streaming client deliberately omits `.timeout(...)` so slow large files that keep
        // delivering bytes are never prematurely killed; idle stalls are caught by `read_timeout`.
        let stream_client = Client::builder()
            .user_agent(&user_agent)
            .connect_timeout(connect_timeout)
            .read_timeout(read_timeout)
            .tcp_keepalive(Duration::from_secs(30))
            .pool_max_idle_per_host(pool_idle)
            .build()
            .map_err(|e| WmlError::Network {
                url: "http-stream-client".into(),
                message: e.to_string(),
            })?;

        Ok(Self {
            metadata_client,
            stream_client,
            config: cfg,
            retry_base_ms: 1000,
        })
    }

    pub fn config(&self) -> DownloadConfig {
        self.config
    }

    #[cfg(test)]
    pub(crate) fn with_retry_base_ms(mut self, ms: u64) -> Self {
        self.retry_base_ms = ms.max(1);
        self
    }

    fn backoff_duration(&self, attempt: usize) -> Duration {
        let shift = attempt.saturating_sub(1).min(4);
        let base_ms = self
            .retry_base_ms
            .saturating_mul(1u64 << shift)
            .min(self.retry_base_ms.saturating_mul(16));
        let max_jitter = (self.retry_base_ms / 3).min(300);
        let jitter_ms = if max_jitter > 0 {
            let mut buf = [0u8; 2];
            if getrandom::getrandom(&mut buf).is_ok() {
                (u16::from_le_bytes(buf) as u64) % (max_jitter + 1)
            } else {
                0
            }
        } else {
            0
        };
        Duration::from_millis(base_ms + jitter_ms)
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
        for attempt in 1..=self.config.max_retries {
            match self.metadata_client.get(url).query(query).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if !status.is_success() {
                        let err = WmlError::HttpStatus {
                            url: url.to_string(),
                            status: status.as_u16(),
                        };
                        if !is_retryable_status(status) {
                            return Err(err);
                        }
                        last_err = Some(err);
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
            if attempt < self.config.max_retries {
                let backoff = self.backoff_duration(attempt);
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
        self.post_json_with_headers(url, body, &[]).await
    }

    pub async fn post_json_with_headers<
        B: serde::Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    >(
        &self,
        url: &str,
        body: &B,
        headers: &[(&str, &str)],
    ) -> Result<T> {
        let mut last_err = None;
        for attempt in 1..=self.config.max_retries {
            let mut req = self.metadata_client.post(url).json(body);
            for &(name, val) in headers {
                req = req.header(name, val);
            }
            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if !status.is_success() {
                        let err = WmlError::HttpStatus {
                            url: url.to_string(),
                            status: status.as_u16(),
                        };
                        if !is_retryable_status(status) {
                            return Err(err);
                        }
                        last_err = Some(err);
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
            if attempt < self.config.max_retries {
                let backoff = self.backoff_duration(attempt);
                tokio::time::sleep(backoff).await;
            }
        }
        Err(last_err.unwrap_or_else(|| WmlError::Network {
            url: url.to_string(),
            message: "request failed".into(),
        }))
    }

    pub async fn get_json_with_headers<T: serde::de::DeserializeOwned>(
        &self,
        url: &str,
        headers: &[(&str, &str)],
    ) -> Result<T> {
        let mut last_err = None;
        for attempt in 1..=self.config.max_retries {
            let mut req = self.metadata_client.get(url);
            for &(name, val) in headers {
                req = req.header(name, val);
            }
            match req.send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if !status.is_success() {
                        let err = WmlError::HttpStatus {
                            url: url.to_string(),
                            status: status.as_u16(),
                        };
                        if !is_retryable_status(status) {
                            return Err(err);
                        }
                        last_err = Some(err);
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
            if attempt < self.config.max_retries {
                let backoff = self.backoff_duration(attempt);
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
        for attempt in 1..=self.config.max_retries {
            match self.metadata_client.get(url).send().await {
                Ok(resp) => {
                    let status = resp.status();
                    if !status.is_success() {
                        let err = WmlError::HttpStatus {
                            url: url.to_string(),
                            status: status.as_u16(),
                        };
                        if !is_retryable_status(status) {
                            return Err(err);
                        }
                        last_err = Some(err);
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
            if attempt < self.config.max_retries {
                let backoff = self.backoff_duration(attempt);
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
        self.download_file_inner(task, None, None)
            .await
            .map_err(|e| e.error)
    }

    /// Downloads a single large file with live byte-level progress events.
    pub async fn download_file_with_progress(
        &self,
        task: &DownloadTask,
        sink: &dyn EventSink,
    ) -> Result<FileDownloadStats> {
        self.download_file_inner(task, Some(sink), None)
            .await
            .map_err(|e| e.error)
    }

    async fn download_file_inner(
        &self,
        task: &DownloadTask,
        standalone_sink: Option<&dyn EventSink>,
        batch_ctx: Option<&BatchSlotContext<'_>>,
    ) -> std::result::Result<FileDownloadStats, FileRunError> {
        let started = Instant::now();
        let first_url = task.urls.first().cloned().unwrap_or_default();

        if task.dest.is_file() {
            let existing_size = fs::metadata(&task.dest).await.map(|m| m.len()).unwrap_or(0);
            match &task.checksum {
                Some(cs) => {
                    let verified =
                        verify_file_checksum(&task.dest, cs)
                            .await
                            .map_err(|e| FileRunError {
                                url: first_url.clone(),
                                attempts: 0,
                                error: e,
                            })?;
                    if verified {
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
                .map_err(|e| FileRunError {
                    url: first_url.clone(),
                    attempts: 0,
                    error: WmlError::io_path(parent, e),
                })?;
        }

        let part_path = part_file_path(&task.dest);
        let max_attempts = self.config.max_retries as u32;
        let mut total_attempts: u32 = 0;
        let mut last_err: Option<(String, WmlError)> = None;

        for url in &task.urls {
            let _ = fs::remove_file(&part_path).await;
            let mut allow_resume = false;

            for attempt in 1..=self.config.max_retries {
                total_attempts += 1;
                if attempt > 1 {
                    if let Some(ctx) = batch_ctx {
                        ctx.runtime.retrying_items.fetch_add(1, Ordering::Relaxed);
                        ctx.runtime.emit_progress(ctx.sink, false);
                    }
                }

                let attempt_res = self
                    .download_once(
                        url,
                        &task.dest,
                        &part_path,
                        task.checksum.as_ref(),
                        &task.label,
                        task.expected_size,
                        attempt as u32,
                        max_attempts,
                        allow_resume,
                        standalone_sink,
                        batch_ctx,
                    )
                    .await;

                if attempt > 1 {
                    if let Some(ctx) = batch_ctx {
                        let _ = ctx.runtime.retrying_items.fetch_update(
                            Ordering::Relaxed,
                            Ordering::Relaxed,
                            |cur| cur.checked_sub(1),
                        );
                    }
                }

                match attempt_res {
                    Ok(bytes) => {
                        return Ok(FileDownloadStats {
                            downloaded: true,
                            bytes,
                            elapsed: started.elapsed(),
                        });
                    }
                    Err((e, can_resume_next)) => {
                        debug!(%url, attempt, error = %e, "download attempt failed");
                        let retryable = is_retryable_error(&e);
                        allow_resume = can_resume_next && retryable;
                        if !allow_resume {
                            if let Some(ctx) = batch_ctx {
                                if let Ok(meta) = fs::metadata(&part_path).await {
                                    ctx.runtime.rollback_progress_bytes(meta.len());
                                }
                            }
                            let _ = fs::remove_file(&part_path).await;
                        }
                        last_err = Some((url.clone(), e));
                        if !retryable {
                            break;
                        }
                        if attempt < self.config.max_retries {
                            let backoff = self.backoff_duration(attempt);
                            tokio::time::sleep(backoff).await;
                        }
                    }
                }
            }
            let _ = fs::remove_file(&part_path).await;
        }

        let (failed_url, error) = last_err.unwrap_or_else(|| {
            (
                first_url,
                WmlError::Network {
                    url: task.urls.first().cloned().unwrap_or_default(),
                    message: "no download URLs provided".into(),
                },
            )
        });
        Err(FileRunError {
            url: failed_url,
            attempts: total_attempts.max(1),
            error,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn download_once(
        &self,
        url: &str,
        dest: &Path,
        part_path: &Path,
        checksum: Option<&Checksum>,
        label: &str,
        expected_size: Option<u64>,
        attempt: u32,
        max_attempts: u32,
        allow_resume: bool,
        standalone_sink: Option<&dyn EventSink>,
        batch_ctx: Option<&BatchSlotContext<'_>>,
    ) -> std::result::Result<u64, (WmlError, bool)> {
        let resume_offset = if allow_resume {
            fs::metadata(part_path).await.map(|m| m.len()).unwrap_or(0)
        } else {
            0
        };

        let mut req = self.stream_client.get(url);
        if resume_offset > 0 {
            req = req.header(RANGE, format!("bytes={resume_offset}-"));
        }

        let resp = req.send().await.map_err(|e| {
            (
                WmlError::Network {
                    url: url.to_string(),
                    message: e.to_string(),
                },
                resume_offset > 0,
            )
        })?;

        let status = resp.status();
        if status == StatusCode::RANGE_NOT_SATISFIABLE {
            let _ = fs::remove_file(part_path).await;
            return Err((
                WmlError::HttpStatus {
                    url: url.to_string(),
                    status: status.as_u16(),
                },
                false,
            ));
        }
        if !status.is_success() {
            return Err((
                WmlError::HttpStatus {
                    url: url.to_string(),
                    status: status.as_u16(),
                },
                false,
            ));
        }

        let accept_ranges = resp
            .headers()
            .get(ACCEPT_RANGES)
            .and_then(|v| v.to_str().ok())
            .map(|v| v.eq_ignore_ascii_case("bytes"))
            .unwrap_or(false)
            || status == StatusCode::PARTIAL_CONTENT;

        let resuming = resume_offset > 0 && status == StatusCode::PARTIAL_CONTENT;
        if resume_offset > 0 && !resuming {
            if let Some(ctx) = batch_ctx {
                ctx.runtime.rollback_progress_bytes(resume_offset);
            }
        }
        let total_bytes = if resuming {
            resp.content_length()
                .map(|rem| resume_offset.saturating_add(rem))
                .or(expected_size)
        } else {
            resp.content_length().or(expected_size)
        };

        let mut file = if resuming {
            OpenOptions::new()
                .append(true)
                .open(part_path)
                .await
                .map_err(|e| (WmlError::io_path(part_path, e), false))?
        } else {
            fs::File::create(part_path)
                .await
                .map_err(|e| (WmlError::io_path(part_path, e), false))?
        };

        let progress_id = standalone_sink.map(|s| {
            let id = next_task_id();
            s.emit(CoreEvent::TransferProgress {
                task_id: id,
                label: label.to_string(),
                downloaded_bytes: if resuming { resume_offset } else { 0 },
                total_bytes,
                speed_bps: 0,
                attempt,
                max_attempts,
                finished: false,
            });
            id
        });

        let mut written: u64 = if resuming { resume_offset } else { 0 };
        let mut session_written: u64 = 0;

        if let Some(ctx) = batch_ctx {
            ctx.sink.emit(CoreEvent::WorkerSlotUpdated {
                batch_id: ctx.runtime.batch_id,
                slot: ctx.slot,
                label: label.to_string(),
                downloaded_bytes: written,
                total_bytes,
                speed_bps: 0,
                attempt,
                max_attempts,
            });
        }

        let mut sha1 = Sha1::new();
        let mut sha256 = Sha256::new();
        let mut sha512 = Sha512::new();
        let mut file_speed = SlidingSpeedEstimator::new(DEFAULT_SPEED_WINDOW);
        let mut last_slot_emit = Instant::now() - PROGRESS_EMIT_INTERVAL;
        let idle_timeout = Duration::from_secs(self.config.read_timeout_secs);

        let mut stream = resp.bytes_stream();
        loop {
            let next_chunk = match tokio::time::timeout(idle_timeout, stream.next()).await {
                Ok(Some(chunk_res)) => chunk_res,
                Ok(None) => break,
                Err(_) => {
                    let _ = file.flush().await;
                    drop(file);
                    if let (Some(s), Some(id)) = (standalone_sink, progress_id) {
                        s.emit(CoreEvent::TransferProgress {
                            task_id: id,
                            label: label.to_string(),
                            downloaded_bytes: written,
                            total_bytes,
                            speed_bps: file_speed.speed_bps(),
                            attempt,
                            max_attempts,
                            finished: true,
                        });
                    }
                    let can_resume = accept_ranges && written > 0;
                    if !can_resume {
                        if let Some(ctx) = batch_ctx {
                            ctx.runtime.rollback_progress_bytes(session_written);
                        }
                    }
                    return Err((
                        WmlError::Network {
                            url: url.to_string(),
                            message: format!(
                                "read idle timeout after {}s",
                                self.config.read_timeout_secs
                            ),
                        },
                        can_resume,
                    ));
                }
            };

            let chunk = match next_chunk {
                Ok(c) => c,
                Err(e) => {
                    let _ = file.flush().await;
                    drop(file);
                    if let (Some(s), Some(id)) = (standalone_sink, progress_id) {
                        s.emit(CoreEvent::TransferProgress {
                            task_id: id,
                            label: label.to_string(),
                            downloaded_bytes: written,
                            total_bytes,
                            speed_bps: file_speed.speed_bps(),
                            attempt,
                            max_attempts,
                            finished: true,
                        });
                    }
                    let can_resume = accept_ranges && written > 0;
                    if !can_resume {
                        if let Some(ctx) = batch_ctx {
                            ctx.runtime.rollback_progress_bytes(session_written);
                        }
                    }
                    return Err((
                        WmlError::Network {
                            url: url.to_string(),
                            message: e.to_string(),
                        },
                        can_resume,
                    ));
                }
            };

            if !resuming {
                match checksum {
                    Some(Checksum::Sha1(_)) => sha1.update(&chunk),
                    Some(Checksum::Sha256(_)) => sha256.update(&chunk),
                    Some(Checksum::Sha512(_)) => sha512.update(&chunk),
                    None => {}
                }
            }

            if let Err(e) = file.write_all(&chunk).await {
                if let Some(ctx) = batch_ctx {
                    ctx.runtime.rollback_progress_bytes(session_written);
                }
                return Err((WmlError::io_path(part_path, e), false));
            }

            let chunk_len = chunk.len() as u64;
            written = written.saturating_add(chunk_len);
            session_written = session_written.saturating_add(chunk_len);
            file_speed.record(chunk_len);

            if let Some(ctx) = batch_ctx {
                ctx.runtime.record_network_chunk(chunk_len);
                let now = Instant::now();
                if now.saturating_duration_since(last_slot_emit) >= PROGRESS_EMIT_INTERVAL {
                    last_slot_emit = now;
                    ctx.sink.emit(CoreEvent::WorkerSlotUpdated {
                        batch_id: ctx.runtime.batch_id,
                        slot: ctx.slot,
                        label: label.to_string(),
                        downloaded_bytes: written,
                        total_bytes,
                        speed_bps: file_speed.speed_bps_at(now),
                        attempt,
                        max_attempts,
                    });
                }
                ctx.runtime.emit_progress(ctx.sink, false);
            } else if let (Some(s), Some(id)) = (standalone_sink, progress_id) {
                let now = Instant::now();
                if now.saturating_duration_since(last_slot_emit) >= PROGRESS_EMIT_INTERVAL {
                    last_slot_emit = now;
                    s.emit(CoreEvent::TransferProgress {
                        task_id: id,
                        label: label.to_string(),
                        downloaded_bytes: written,
                        total_bytes,
                        speed_bps: file_speed.speed_bps_at(now),
                        attempt,
                        max_attempts,
                        finished: false,
                    });
                }
            }
        }

        if let Err(e) = file.flush().await {
            if let Some(ctx) = batch_ctx {
                ctx.runtime.rollback_progress_bytes(session_written);
            }
            return Err((WmlError::io_path(part_path, e), false));
        }
        drop(file);

        if let (Some(s), Some(id)) = (standalone_sink, progress_id) {
            s.emit(CoreEvent::TransferProgress {
                task_id: id,
                label: label.to_string(),
                downloaded_bytes: written,
                total_bytes: total_bytes.or(Some(written)),
                speed_bps: file_speed.speed_bps(),
                attempt,
                max_attempts,
                finished: true,
            });
        }

        if let Some(cs) = checksum {
            let valid = if resuming {
                verify_file_checksum(part_path, cs)
                    .await
                    .map_err(|e| (e, false))?
            } else {
                let actual = match cs {
                    Checksum::Sha1(_) => hex_encode(&sha1.finalize()),
                    Checksum::Sha256(_) => hex_encode(&sha256.finalize()),
                    Checksum::Sha512(_) => hex_encode(&sha512.finalize()),
                };
                actual == cs.expected().to_ascii_lowercase()
            };

            if !valid {
                let actual = compute_file_checksum(part_path, cs)
                    .await
                    .unwrap_or_else(|_| "<unreadable>".to_string());
                let _ = fs::remove_file(part_path).await;
                if let Some(ctx) = batch_ctx {
                    ctx.runtime.rollback_progress_bytes(written);
                }
                return Err((
                    WmlError::ChecksumMismatch {
                        path: dest.to_path_buf(),
                        expected: cs.expected().to_ascii_lowercase(),
                        actual,
                    },
                    false,
                ));
            }
        }

        if dest.exists() {
            let _ = fs::remove_file(dest).await;
        }
        if let Err(e) = fs::rename(part_path, dest).await {
            if let Some(ctx) = batch_ctx {
                ctx.runtime.rollback_progress_bytes(session_written);
            }
            return Err((WmlError::io_path(dest, e), false));
        }

        Ok(written)
    }

    /// Downloads many files concurrently with fixed worker slots, byte-level ETA, and a
    /// low-concurrency rescue retry pass for any items that fail in pass 1.
    pub async fn download_many(
        &self,
        stage_kind: &str,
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
        let runtime = Arc::new(BatchRuntime::new(batch_id, &tasks));
        let concurrency = self.config.concurrency.min(total).max(1);

        sink.emit(CoreEvent::BatchStarted {
            batch_id,
            stage_kind: stage_kind.to_string(),
            total_items: total,
            total_bytes: runtime.known_total_bytes(),
            concurrency,
        });
        runtime.emit_progress(sink, true);

        let pass1_failures = self
            .run_batch_pass(tasks, concurrency, &runtime, sink, false)
            .await;

        let mut final_failures: Vec<DownloadFailureDetail> = Vec::new();

        if !pass1_failures.is_empty() {
            let rescue_concurrency = concurrency.min(4).max(1);
            sink.emit(CoreEvent::Notice(
                CoreNotice::info("download_rescue_retry")
                    .with_param("count", pass1_failures.len().to_string())
                    .with_param("concurrency", rescue_concurrency.to_string()),
            ));

            let mut pass1_attempts: std::collections::HashMap<PathBuf, u32> =
                std::collections::HashMap::with_capacity(pass1_failures.len());
            let mut rescue_tasks = Vec::with_capacity(pass1_failures.len());
            for (task, err) in pass1_failures {
                pass1_attempts.insert(task.dest.clone(), err.attempts);
                rescue_tasks.push(task);
            }

            let pass2_failures = self
                .run_batch_pass(rescue_tasks, rescue_concurrency, &runtime, sink, true)
                .await;

            for (task, err) in pass2_failures {
                let prior = pass1_attempts.get(&task.dest).copied().unwrap_or(0);
                let total_attempts = prior.saturating_add(err.attempts);
                warn!(label = %task.label, url = %err.url, attempts = total_attempts, error = %err.error, "download failed after rescue pass");
                final_failures.push(DownloadFailureDetail {
                    label: task.label,
                    url: err.url,
                    attempts: total_attempts,
                    error: CoreError::from(&err.error),
                });
            }
        }

        runtime.emit_progress(sink, true);

        let elapsed = started.elapsed();
        let downloaded = runtime.downloaded_items.load(Ordering::Relaxed);
        let cached = runtime.cached_items.load(Ordering::Relaxed);
        let failed = final_failures.len();
        let total_network_bytes = runtime.network_bytes.load(Ordering::Relaxed);

        sink.emit(CoreEvent::BatchFinished {
            batch_id,
            stage_kind: stage_kind.to_string(),
            downloaded_items: downloaded,
            cached_items: cached,
            failed_items: failed,
            total_bytes: total_network_bytes,
            elapsed_ms: elapsed.as_millis() as u64,
            failures: final_failures.clone(),
        });

        if let Some(first) = final_failures.first() {
            return Err(WmlError::Network {
                url: first.url.clone(),
                message: format!(
                    "download batch failed ({} of {} failed): {}: {}",
                    final_failures.len(),
                    total,
                    first.label,
                    first.error.detail
                ),
            });
        }

        Ok(BatchDownloadStats {
            total,
            downloaded,
            cached,
            downloaded_bytes: total_network_bytes,
            elapsed,
        })
    }

    async fn run_batch_pass(
        &self,
        tasks: Vec<DownloadTask>,
        concurrency: usize,
        runtime: &Arc<BatchRuntime>,
        sink: &dyn EventSink,
        is_rescue_pass: bool,
    ) -> Vec<(DownloadTask, FileRunError)> {
        let slots = Arc::new(SlotPool::new(concurrency));
        let mut failed: Vec<(DownloadTask, FileRunError)> = Vec::new();

        let mut results = stream::iter(tasks.into_iter().map(|task| {
            let dl = self.clone();
            let runtime = runtime.clone();
            let slots = slots.clone();
            async move {
                let slot = slots.acquire();
                let ctx = BatchSlotContext {
                    runtime: runtime.clone(),
                    slot,
                    sink,
                };
                let res = dl.download_file_inner(&task, None, Some(&ctx)).await;
                sink.emit(CoreEvent::WorkerSlotCleared {
                    batch_id: runtime.batch_id,
                    slot,
                });
                slots.release(slot);

                match res {
                    Ok(stats) => {
                        if is_rescue_pass {
                            let _ = runtime.retrying_items.fetch_update(
                                Ordering::Relaxed,
                                Ordering::Relaxed,
                                |cur| cur.checked_sub(1),
                            );
                        }
                        if stats.downloaded {
                            runtime.downloaded_items.fetch_add(1, Ordering::Relaxed);
                            match task.expected_size {
                                Some(exp) => runtime.adjust_expected_size(exp, stats.bytes),
                                None => runtime.resolve_unknown_size(stats.bytes),
                            }
                        } else {
                            runtime.cached_items.fetch_add(1, Ordering::Relaxed);
                            match task.expected_size {
                                Some(exp) => {
                                    runtime.adjust_expected_size(exp, stats.bytes);
                                    runtime
                                        .progress_bytes
                                        .fetch_add(stats.bytes, Ordering::Relaxed);
                                }
                                None => {
                                    runtime.resolve_unknown_size(stats.bytes);
                                    runtime
                                        .progress_bytes
                                        .fetch_add(stats.bytes, Ordering::Relaxed);
                                }
                            }
                        }
                        runtime.completed_items.fetch_add(1, Ordering::Relaxed);
                        runtime.emit_progress(sink, false);
                        Ok(())
                    }
                    Err(err) => {
                        if is_rescue_pass {
                            let _ = runtime.retrying_items.fetch_update(
                                Ordering::Relaxed,
                                Ordering::Relaxed,
                                |cur| cur.checked_sub(1),
                            );
                            runtime.failed_items.fetch_add(1, Ordering::Relaxed);
                        } else {
                            runtime.retrying_items.fetch_add(1, Ordering::Relaxed);
                        }
                        runtime.emit_progress(sink, false);
                        Err((task, err))
                    }
                }
            }
        }))
        .buffer_unordered(concurrency);

        while let Some(res) = results.next().await {
            if let Err(pair) = res {
                failed.push(pair);
            }
        }
        failed
    }
}

fn is_retryable_status(status: StatusCode) -> bool {
    status == StatusCode::REQUEST_TIMEOUT
        || status == StatusCode::TOO_MANY_REQUESTS
        || status == StatusCode::RANGE_NOT_SATISFIABLE
        || status.is_server_error()
}

fn is_retryable_error(err: &WmlError) -> bool {
    match err {
        WmlError::Network { .. } | WmlError::ChecksumMismatch { .. } => true,
        WmlError::HttpStatus { status, .. } => StatusCode::from_u16(*status)
            .map(is_retryable_status)
            .unwrap_or(true),
        _ => false,
    }
}

fn part_file_path(dest: &Path) -> PathBuf {
    let mut os = dest.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

async fn compute_file_checksum(path: &Path, checksum: &Checksum) -> Result<String> {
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
    Ok(actual)
}

pub async fn verify_file_checksum(path: &Path, checksum: &Checksum) -> Result<bool> {
    let actual = compute_file_checksum(path, checksum).await?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    struct RecordingSink {
        events: Mutex<Vec<CoreEvent>>,
    }

    impl RecordingSink {
        fn new() -> Self {
            Self {
                events: Mutex::new(Vec::new()),
            }
        }
    }

    impl EventSink for RecordingSink {
        fn emit(&self, event: CoreEvent) {
            self.events.lock().unwrap().push(event);
        }
    }

    #[test]
    fn sliding_speed_estimator_computes_speed_and_eta_across_mixed_sizes() {
        let t0 = Instant::now();
        let mut est = SlidingSpeedEstimator::new_at(Duration::from_secs(5), t0);

        // First 5 seconds: mixed small and large chunks averaging 1000 B/s
        est.record_at(t0 + Duration::from_secs(1), 200);
        est.record_at(t0 + Duration::from_secs(2), 1800);
        est.record_at(t0 + Duration::from_secs(3), 500);
        est.record_at(t0 + Duration::from_secs(4), 1500);
        est.record_at(t0 + Duration::from_secs(5), 1000);
        assert_eq!(est.speed_bps_at(t0 + Duration::from_secs(5)), 1000);
        // 5000 / 15000 downloaded -> 10000 remaining at 1000 B/s = 10s
        assert_eq!(
            est.eta_secs_at(t0 + Duration::from_secs(5), 5_000, 15_000),
            Some(10)
        );

        // At t=6s, the 1s sample (200 B) ages out and a 2200 B chunk arrives -> 7000 B / 5s = 1400 B/s
        est.record_at(t0 + Duration::from_secs(6), 2200);
        assert_eq!(est.speed_bps_at(t0 + Duration::from_secs(6)), 1400);
        assert_eq!(
            est.eta_secs_at(t0 + Duration::from_secs(6), 7_200, 14_200),
            Some(5)
        );
        // Completed -> ETA 0
        assert_eq!(
            est.eta_secs_at(t0 + Duration::from_secs(6), 15_000, 15_000),
            Some(0)
        );
    }

    #[tokio::test]
    async fn streaming_download_uses_read_idle_timeout_not_short_total_timeout() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test server");
        let addr = listener.local_addr().unwrap();

        // Sends 4 chunks spaced 450ms apart (~1.8s total), exceeding the 1s read_timeout in total
        // duration while never going idle for >= 1s.
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().expect("accept");
            let mut req_buf = [0u8; 1024];
            let _ = stream.read(&mut req_buf);
            let chunks: [&[u8]; 4] = [b"chunk-1-", b"chunk-2-", b"chunk-3-", b"chunk-4!"];
            let total_len: usize = chunks.iter().map(|c| c.len()).sum();
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {total_len}\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(header.as_bytes()).unwrap();
            stream.flush().unwrap();
            for chunk in chunks {
                std::thread::sleep(Duration::from_millis(450));
                stream.write_all(chunk).unwrap();
                stream.flush().unwrap();
            }
        });

        let dl = Downloader::with_config(DownloadConfig {
            concurrency: 2,
            connect_timeout_secs: 2,
            read_timeout_secs: 1,
            max_retries: 1,
        })
        .unwrap()
        .with_retry_base_ms(10);

        let dir = tempfile::tempdir().unwrap();
        let dest = dir.path().join("slow_stream.bin");
        let task = DownloadTask {
            urls: vec![format!("http://{addr}/slow")],
            dest: dest.clone(),
            checksum: None,
            label: "slow_stream.bin".into(),
            expected_size: Some(32),
        };

        let stats = dl
            .download_file(&task)
            .await
            .expect("slow continuous stream should succeed without hitting a short total timeout");
        assert!(stats.downloaded);
        assert_eq!(stats.bytes, 32);
        assert_eq!(
            std::fs::read(&dest).unwrap(),
            b"chunk-1-chunk-2-chunk-3-chunk-4!"
        );
        server.join().unwrap();
    }

    #[tokio::test]
    async fn low_concurrency_rescue_pass_recovers_and_records_full_failure_details() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind local test server");
        let addr = listener.local_addr().unwrap();
        let flaky_hits = Arc::new(AtomicUsize::new(0));
        let flaky_hits_srv = flaky_hits.clone();

        // /flaky fails the first 2 attempts (exhausting pass 1 with max_retries=2), then succeeds in pass 2 rescue!
        // /always-fail always returns 503 so we verify DownloadFailureDetail is recorded completely.
        let server = std::thread::spawn(move || {
            for _ in 0..7 {
                let Ok((mut stream, _)) = listener.accept() else {
                    break;
                };
                let mut buf = [0u8; 1024];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                if req.starts_with("GET /flaky ") {
                    let hit = flaky_hits_srv.fetch_add(1, Ordering::SeqCst) + 1;
                    if hit <= 2 {
                        let _ = stream.write_all(
                            b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                        );
                    } else {
                        let body = b"rescued-ok";
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = stream.write_all(resp.as_bytes());
                        let _ = stream.write_all(body);
                    }
                } else {
                    let _ = stream.write_all(
                        b"HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                }
                let _ = stream.flush();
            }
        });

        let dl = Downloader::with_config(DownloadConfig {
            concurrency: 6,
            connect_timeout_secs: 2,
            read_timeout_secs: 2,
            max_retries: 2,
        })
        .unwrap()
        .with_retry_base_ms(10);

        let dir = tempfile::tempdir().unwrap();
        let flaky_dest = dir.path().join("flaky.ogg");
        let broken_dest = dir.path().join("broken.ogg");
        let tasks = vec![
            DownloadTask {
                urls: vec![format!("http://{addr}/flaky")],
                dest: flaky_dest.clone(),
                checksum: None,
                label: "assets/flaky.ogg".into(),
                expected_size: Some(10),
            },
            DownloadTask {
                urls: vec![format!("http://{addr}/always-fail")],
                dest: broken_dest.clone(),
                checksum: None,
                label: "assets/broken.ogg".into(),
                expected_size: Some(10),
            },
        ];

        let sink = RecordingSink::new();
        let res = dl.download_many("assets", tasks, &sink).await;
        assert!(res.is_err(), "batch should fail because broken.ogg failed");

        // Verify flaky.ogg succeeded in the rescue pass!
        assert_eq!(std::fs::read(&flaky_dest).unwrap(), b"rescued-ok");
        assert!(!broken_dest.exists());

        let events = sink.events.lock().unwrap();
        assert!(
            events.iter().any(|e| matches!(
                e,
                CoreEvent::Notice(n) if n.code == "download_rescue_retry"
            )),
            "expected download_rescue_retry notice"
        );

        let finished = events
            .iter()
            .find_map(|e| match e {
                CoreEvent::BatchFinished {
                    downloaded_items,
                    failed_items,
                    failures,
                    ..
                } => Some((*downloaded_items, *failed_items, failures.clone())),
                _ => None,
            })
            .expect("expected BatchFinished event");

        assert_eq!(finished.0, 1);
        assert_eq!(finished.1, 1);
        assert_eq!(finished.2.len(), 1);
        let fail = &finished.2[0];
        assert_eq!(fail.label, "assets/broken.ogg");
        assert_eq!(fail.url, format!("http://{addr}/always-fail"));
        assert_eq!(fail.attempts, 4); // 2 in pass 1 + 2 in rescue pass 2
        assert_eq!(fail.error.code, crate::protocol::ErrorCode::HttpStatus);

        server.join().unwrap();
    }
}

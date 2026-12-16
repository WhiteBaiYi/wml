use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

pub use crate::protocol::{
    CoreEvent, CoreNotice, DownloadFailureDetail, LogStream, NoticeLevel,
};

static NEXT_TASK_ID: AtomicU64 = AtomicU64::new(1);

/// Allocates a unique task identifier for transfer and batch progress events.
pub fn next_task_id() -> u64 {
    NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed)
}

/// Callback sink implemented by frontends (CLI, TUI, GUI, tests) to consume structured [`CoreEvent`]s.
pub trait EventSink: Send + Sync {
    fn emit(&self, event: CoreEvent);
}

/// Ergonomic helpers on any [`EventSink`] for emitting structured protocol events.
pub trait EventSinkExt: EventSink {
    fn stage(&self, step: usize, total: usize, code: impl Into<String>) {
        self.emit(CoreEvent::StageStarted {
            step,
            total,
            code: code.into(),
            params: BTreeMap::new(),
        });
    }

    fn stage_with(
        &self,
        step: usize,
        total: usize,
        code: impl Into<String>,
        params: BTreeMap<String, String>,
    ) {
        self.emit(CoreEvent::StageStarted {
            step,
            total,
            code: code.into(),
            params,
        });
    }

    fn completed(&self, code: impl Into<String>, params: BTreeMap<String, String>) {
        self.emit(CoreEvent::ItemCompleted {
            code: code.into(),
            params,
        });
    }

    fn notice_info(&self, code: impl Into<String>, params: BTreeMap<String, String>) {
        self.emit(CoreEvent::Notice(CoreNotice {
            level: NoticeLevel::Info,
            code: code.into(),
            params,
        }));
    }

    fn notice_warn(&self, code: impl Into<String>, params: BTreeMap<String, String>) {
        self.emit(CoreEvent::Notice(CoreNotice {
            level: NoticeLevel::Warning,
            code: code.into(),
            params,
        }));
    }

    fn finished(&self, code: impl Into<String>, params: BTreeMap<String, String>) {
        self.emit(CoreEvent::Finished {
            code: code.into(),
            params,
        });
    }
}

impl<T: EventSink + ?Sized> EventSinkExt for T {}

/// Helper to build a `BTreeMap<String, String>` concisely for structured events.
pub fn params_from<const N: usize>(pairs: [(&str, String); N]) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (k, v) in pairs {
        map.insert(k.to_string(), v);
    }
    map
}

/// No-op [`EventSink`] suitable for silent mode, JSON output, and unit tests.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullEventSink;

impl EventSink for NullEventSink {
    fn emit(&self, _event: CoreEvent) {}
}

/// Monotonic stage counter shared across top-level and nested operations (for example
/// `install_modpack` -> `install_instance` -> `ensure_version_files`) so terminal stage
/// numbers strictly increase `[1/N] .. [N/N]` without resetting or overflowing.
#[derive(Debug)]
pub struct StageTracker {
    current: AtomicUsize,
    total: AtomicUsize,
}

impl StageTracker {
    pub fn new(total: usize) -> Self {
        Self {
            current: AtomicUsize::new(0),
            total: AtomicUsize::new(total.max(1)),
        }
    }

    pub fn current(&self) -> usize {
        self.current.load(Ordering::Relaxed)
    }

    pub fn total(&self) -> usize {
        self.total.load(Ordering::Relaxed)
    }

    /// Raises `total` if a dynamic workflow discovers additional stages, never shrinking it.
    pub fn ensure_total(&self, min_total: usize) {
        let _ = self
            .total
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |cur| {
                (min_total > cur).then_some(min_total)
            });
    }

    /// Advances by one stage and emits [`CoreEvent::StageStarted`].
    pub fn next(&self, sink: &dyn EventSink, code: impl Into<String>) -> usize {
        self.next_with(sink, code, BTreeMap::new())
    }

    /// Advances by one stage with parameters and emits [`CoreEvent::StageStarted`].
    pub fn next_with(
        &self,
        sink: &dyn EventSink,
        code: impl Into<String>,
        params: BTreeMap<String, String>,
    ) -> usize {
        let step = self.current.fetch_add(1, Ordering::Relaxed) + 1;
        self.ensure_total(step);
        let total = self.total.load(Ordering::Relaxed);
        sink.stage_with(step, total, code, params);
        step
    }
}

/// Formats a byte count into a clean human-readable string (`1.42 KiB`, `27.4 MiB`, etc.).
pub fn format_bytes(bytes: u64) -> String {
    const KIB: f64 = 1024.0;
    const MIB: f64 = 1024.0 * 1024.0;
    const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

    let b = bytes as f64;
    if b >= GIB {
        format!("{:.2} GiB", b / GIB)
    } else if b >= MIB {
        format!("{:.1} MiB", b / MIB)
    } else if b >= KIB {
        format!("{:.1} KiB", b / KIB)
    } else {
        format!("{bytes} B")
    }
}

/// Formats a duration concisely (`0.4s`, `12.3s`, `1m 24s`).
pub fn format_duration(dur: Duration) -> String {
    let secs = dur.as_secs_f64();
    if secs < 60.0 {
        format!("{secs:.1}s")
    } else {
        let total = dur.as_secs();
        let mins = total / 60;
        let rem = total % 60;
        format!("{mins}m {rem:02}s")
    }
}

/// Formats transfer throughput (`6.4 MiB/s`).
pub fn format_speed(bytes: u64, elapsed: Duration) -> String {
    let secs = elapsed.as_secs_f64();
    if secs <= 0.001 || bytes == 0 {
        return "0 B/s".to_string();
    }
    let bps = (bytes as f64 / secs) as u64;
    format!("{}/s", format_bytes(bps))
}

/// Formats an ETA duration in seconds (`mm:ss` or `hh:mm:ss`).
pub fn format_eta(secs: u64) -> String {
    if secs >= 3600 {
        let hours = secs / 3600;
        let mins = (secs % 3600) / 60;
        let rem = secs % 60;
        format!("{hours:02}:{mins:02}:{rem:02}")
    } else {
        let mins = secs / 60;
        let rem = secs % 60;
        format!("{mins:02}:{rem:02}")
    }
}

/// Truncates a long file label from the left so the filename stays visible in progress bars.
pub fn truncate_label(label: &str, max_chars: usize) -> String {
    let count = label.chars().count();
    if count <= max_chars || max_chars < 4 {
        return label.to_string();
    }
    let skip = count - (max_chars - 3);
    let tail: String = label.chars().skip(skip).collect();
    format!("...{tail}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_human_readable_sizes_and_durations() {
        assert_eq!(format_bytes(512), "512 B");
        assert_eq!(format_bytes(2048), "2.0 KiB");
        assert_eq!(format_bytes(10 * 1024 * 1024), "10.0 MiB");
        assert_eq!(format_duration(Duration::from_millis(12500)), "12.5s");
        assert_eq!(format_duration(Duration::from_secs(95)), "1m 35s");
    }

    #[test]
    fn formats_eta_cleanly() {
        assert_eq!(format_eta(0), "00:00");
        assert_eq!(format_eta(65), "01:05");
        assert_eq!(format_eta(3661), "01:01:01");
    }

    #[test]
    fn stage_tracker_is_strictly_monotonic_across_nested_calls() {
        use std::sync::Mutex;

        struct RecordingSink(Mutex<Vec<(usize, usize, String)>>);
        impl EventSink for RecordingSink {
            fn emit(&self, event: CoreEvent) {
                if let CoreEvent::StageStarted {
                    step, total, code, ..
                } = event
                {
                    self.0.lock().unwrap().push((step, total, code));
                }
            }
        }

        let sink = RecordingSink(Mutex::new(Vec::new()));
        let tracker = StageTracker::new(4);
        assert_eq!(tracker.next(&sink, "extract"), 1);
        // Simulate nested workflow adding extra stages dynamically
        tracker.ensure_total(6);
        assert_eq!(tracker.next(&sink, "fetch_manifest"), 2);
        assert_eq!(tracker.next(&sink, "download_libraries"), 3);
        assert_eq!(tracker.next(&sink, "download_assets"), 4);
        assert_eq!(tracker.next(&sink, "download_modpack_files"), 5);
        assert_eq!(tracker.next(&sink, "apply_overrides"), 6);

        let recorded = sink.0.lock().unwrap();
        assert_eq!(recorded.len(), 6);
        for (idx, (step, total, _)) in recorded.iter().enumerate() {
            assert_eq!(*step, idx + 1);
            assert!(*step <= *total);
        }
        assert_eq!(recorded.last().unwrap().1, 6);
    }

    #[test]
    fn truncates_long_labels_preserving_filename() {
        let short = truncate_label("mods/sodium.jar", 30);
        assert_eq!(short, "mods/sodium.jar");
        let long = truncate_label("org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-windows.jar", 28);
        assert!(long.starts_with("..."));
        assert!(long.ends_with("windows.jar"));
        assert_eq!(long.chars().count(), 28);
    }
}

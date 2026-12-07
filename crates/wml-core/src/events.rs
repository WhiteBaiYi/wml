use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static NEXT_TASK_ID: AtomicU64 = AtomicU64::new(1);

/// Allocates a unique task identifier for progress spinners, file bars, and batch downloads.
pub fn next_task_id() -> u64 {
    NEXT_TASK_ID.fetch_add(1, Ordering::Relaxed)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameOutputStream {
    Stdout,
    Stderr,
}

/// UI-agnostic structured events emitted by `wml-core` operations.
///
/// CLI, TUI, or GUI frontends implement [`EventSink`] to render these events however they wish.
#[derive(Debug, Clone)]
pub enum ProgressEvent {
    Header {
        title: String,
    },
    SetTotalSteps {
        total: usize,
    },
    Step {
        title: String,
    },
    Ok {
        message: String,
    },
    Detail {
        message: String,
    },
    Warn {
        message: String,
    },
    Finish {
        summary: String,
    },
    SpinnerStart {
        id: u64,
        message: String,
    },
    SpinnerFinish {
        id: u64,
    },
    FileProgressStart {
        id: u64,
        label: String,
        total_bytes: Option<u64>,
    },
    FileProgressUpdate {
        id: u64,
        downloaded_bytes: u64,
        total_bytes: Option<u64>,
    },
    FileProgressFinish {
        id: u64,
    },
    BatchStart {
        id: u64,
        title: String,
        total_items: u64,
    },
    BatchProgress {
        id: u64,
        completed: u64,
        total: u64,
        downloaded_bytes: u64,
        elapsed: Duration,
        current_label: String,
        cached: bool,
    },
    BatchFinish {
        id: u64,
    },
    DeviceCodePrompt {
        verification_uri: String,
        user_code: String,
    },
    GameLaunching {
        instance: String,
        minecraft_version: String,
        loader: String,
        java_major: u32,
    },
    GameOutput {
        stream: GameOutputStream,
        line: String,
    },
}

/// Callback sink implemented by frontends (CLI, TUI, GUI, tests) to consume core progress events.
pub trait EventSink: Send + Sync {
    fn emit(&self, event: ProgressEvent);
}

/// Ergonomic helper methods available on any [`EventSink`] (including `&dyn EventSink`).
pub trait EventSinkExt: EventSink {
    fn header(&self, title: impl Into<String>) {
        self.emit(ProgressEvent::Header {
            title: title.into(),
        });
    }

    fn set_total_steps(&self, total: usize) {
        self.emit(ProgressEvent::SetTotalSteps { total });
    }

    fn next_step(&self, title: impl Into<String>) {
        self.emit(ProgressEvent::Step {
            title: title.into(),
        });
    }

    fn ok(&self, message: impl Into<String>) {
        self.emit(ProgressEvent::Ok {
            message: message.into(),
        });
    }

    fn detail(&self, message: impl Into<String>) {
        self.emit(ProgressEvent::Detail {
            message: message.into(),
        });
    }

    fn warn(&self, message: impl Into<String>) {
        self.emit(ProgressEvent::Warn {
            message: message.into(),
        });
    }

    fn finish(&self, summary: impl Into<String>) {
        self.emit(ProgressEvent::Finish {
            summary: summary.into(),
        });
    }
}

impl<T: EventSink + ?Sized> EventSinkExt for T {}

/// RAII guard for an active spinner event; automatically emits [`ProgressEvent::SpinnerFinish`] on drop.
pub struct SpinnerGuard<'a> {
    sink: &'a dyn EventSink,
    id: u64,
    finished: bool,
}

impl<'a> SpinnerGuard<'a> {
    pub fn start(sink: &'a dyn EventSink, message: impl Into<String>) -> Self {
        let id = next_task_id();
        sink.emit(ProgressEvent::SpinnerStart {
            id,
            message: message.into(),
        });
        Self {
            sink,
            id,
            finished: false,
        }
    }

    pub fn finish(mut self) {
        if !self.finished {
            self.sink.emit(ProgressEvent::SpinnerFinish { id: self.id });
            self.finished = true;
        }
    }
}

impl Drop for SpinnerGuard<'_> {
    fn drop(&mut self) {
        if !self.finished {
            self.sink.emit(ProgressEvent::SpinnerFinish { id: self.id });
            self.finished = true;
        }
    }
}

/// No-op [`EventSink`] suitable for silent mode, JSON output, and unit tests.
#[derive(Debug, Default, Clone, Copy)]
pub struct NullEventSink;

impl EventSink for NullEventSink {
    fn emit(&self, _event: ProgressEvent) {}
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
    fn truncates_long_labels_preserving_filename() {
        let short = truncate_label("mods/sodium.jar", 30);
        assert_eq!(short, "mods/sodium.jar");
        let long = truncate_label("org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-windows.jar", 28);
        assert!(long.starts_with("..."));
        assert!(long.ends_with("windows.jar"));
        assert_eq!(long.chars().count(), 28);
    }
}

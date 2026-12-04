use std::io::IsTerminal;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};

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

/// Segmented step-by-step terminal progress reporter written exclusively to `stderr`
/// (preserving clean `stdout` for piping and `--json`).
#[derive(Clone)]
pub struct StepReporter {
    silent: bool,
    color: bool,
    total_steps: Arc<AtomicUsize>,
    current_step: Arc<AtomicUsize>,
    started_at: Instant,
}

impl StepReporter {
    pub fn new(total_steps: usize, silent: bool, no_color: bool) -> Self {
        let is_tty = std::io::stderr().is_terminal();
        Self {
            silent,
            color: !silent && !no_color && is_tty,
            total_steps: Arc::new(AtomicUsize::new(total_steps.max(1))),
            current_step: Arc::new(AtomicUsize::new(0)),
            started_at: Instant::now(),
        }
    }

    pub fn set_total_steps(&self, total: usize) {
        self.total_steps.store(total.max(1), Ordering::SeqCst);
    }

    pub fn silent() -> Self {
        Self::new(1, true, true)
    }

    pub fn is_silent(&self) -> bool {
        self.silent
    }

    pub fn elapsed(&self) -> Duration {
        self.started_at.elapsed()
    }

    /// Prints the top-level operation header before segmented steps begin.
    pub fn header(&self, title: &str) {
        if self.silent {
            return;
        }
        if self.color {
            eprintln!("\x1b[1m{title}\x1b[0m\n");
        } else {
            eprintln!("{title}\n");
        }
    }

    /// Advances to the next numbered stage and prints `[k/N] <title>`.
    pub fn next_step(&self, title: &str) {
        if self.silent {
            return;
        }
        let step = self.current_step.fetch_add(1, Ordering::SeqCst) + 1;
        let total = self.total_steps.load(Ordering::SeqCst).max(step);
        if self.color {
            eprintln!("\x1b[1;36m[{step}/{total}]\x1b[0m \x1b[1m{title}\x1b[0m");
        } else {
            eprintln!("[{step}/{total}] {title}");
        }
    }

    /// Prints an indented completed sub-item with a green checkmark.
    pub fn ok(&self, msg: &str) {
        if self.silent {
            return;
        }
        if self.color {
            eprintln!("  \x1b[32m✓\x1b[0m {msg}");
        } else {
            eprintln!("  [ok] {msg}");
        }
    }

    /// Prints a subtle indented detail line.
    pub fn detail(&self, msg: &str) {
        if self.silent {
            return;
        }
        if self.color {
            eprintln!("  \x1b[2m· {msg}\x1b[0m");
        } else {
            eprintln!("  - {msg}");
        }
    }

    /// Prints an indented warning line.
    pub fn warn(&self, msg: &str) {
        if self.silent {
            return;
        }
        if self.color {
            eprintln!("  \x1b[33m!\x1b[0m {msg}");
        } else {
            eprintln!("  [warn] {msg}");
        }
    }

    /// Prints the final completion banner with total elapsed time.
    pub fn finish(&self, summary: &str) {
        if self.silent {
            return;
        }
        let elapsed = format_duration(self.started_at.elapsed());
        if crate::i18n::is_zh() {
            if self.color {
                eprintln!("\n\x1b[1;32m完成\x1b[0m (用时 {elapsed}) — {summary}");
            } else {
                eprintln!("\n完成 (用时 {elapsed}) - {summary}");
            }
        } else if self.color {
            eprintln!("\n\x1b[1;32mDone\x1b[0m in {elapsed} — {summary}");
        } else {
            eprintln!("\nDone in {elapsed} - {summary}");
        }
    }

    /// Creates an indeterminate spinner on `stderr` for network/metadata/extraction tasks.
    pub fn spinner(&self, msg: &str) -> ProgressBar {
        if self.silent {
            return ProgressBar::hidden();
        }
        let pb = ProgressBar::with_draw_target(None, ProgressDrawTarget::stderr());
        let tmpl = if self.color {
            "  {spinner:.cyan} {msg} ({elapsed_precise})"
        } else {
            "  {spinner} {msg} ({elapsed_precise})"
        };
        let style = ProgressStyle::with_template(tmpl)
            .unwrap_or_else(|_| ProgressStyle::default_spinner())
            .tick_strings(&["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏", "✓"]);
        pb.set_style(style);
        pb.set_message(msg.to_string());
        pb.enable_steady_tick(Duration::from_millis(80));
        pb
    }

    /// Creates a byte-level download progress bar for single large files (client JAR, installer JAR).
    pub fn bytes_bar(&self, total_bytes: Option<u64>, label: &str) -> ProgressBar {
        if self.silent {
            return ProgressBar::hidden();
        }
        let pb = match total_bytes {
            Some(len) if len > 0 => {
                let pb = ProgressBar::with_draw_target(Some(len), ProgressDrawTarget::stderr());
                let tmpl = if self.color {
                    "  {msg} [{bar:28.cyan/blue}] {percent:>3}% {bytes}/{total_bytes} ({bytes_per_sec}, eta {eta})"
                } else {
                    "  {msg} [{bar:28}] {percent:>3}% {bytes}/{total_bytes} ({bytes_per_sec}, eta {eta})"
                };
                let style = ProgressStyle::with_template(tmpl)
                    .unwrap_or_else(|_| ProgressStyle::default_bar())
                    .progress_chars("=> ");
                pb.set_style(style);
                pb
            }
            _ => {
                let pb = ProgressBar::with_draw_target(None, ProgressDrawTarget::stderr());
                let style = ProgressStyle::with_template(
                    "  {spinner} {msg} {bytes} ({bytes_per_sec})",
                )
                .unwrap_or_else(|_| ProgressStyle::default_spinner());
                pb.set_style(style);
                pb.enable_steady_tick(Duration::from_millis(100));
                pb
            }
        };
        pb.set_message(label.to_string());
        pb
    }

    /// Creates a batch progress bar for concurrent multi-file downloads (libraries, assets, mods).
    pub fn batch_bar(&self, total_items: u64, label: &str) -> ProgressBar {
        if self.silent {
            return ProgressBar::hidden();
        }
        let pb = ProgressBar::with_draw_target(Some(total_items), ProgressDrawTarget::stderr());
        let tmpl = if self.color {
            "  [{bar:28.cyan/blue}] {pos}/{len} ({percent:>3}%) · {msg}"
        } else {
            "  [{bar:28}] {pos}/{len} ({percent:>3}%) - {msg}"
        };
        let style = ProgressStyle::with_template(tmpl)
            .unwrap_or_else(|_| ProgressStyle::default_bar())
            .progress_chars("=> ");
        pb.set_style(style);
        pb.set_message(label.to_string());
        pb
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
    fn truncates_long_labels_preserving_filename() {
        let short = truncate_label("mods/sodium.jar", 30);
        assert_eq!(short, "mods/sodium.jar");
        let long = truncate_label("org/lwjgl/lwjgl/3.3.3/lwjgl-3.3.3-natives-windows.jar", 28);
        assert!(long.starts_with("..."));
        assert!(long.ends_with("windows.jar"));
        assert_eq!(long.chars().count(), 28);
    }
}

use std::collections::HashMap;
use std::io::IsTerminal;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use wml_core::events::{
    format_bytes, format_duration, format_speed, truncate_label, EventSink, GameOutputStream,
    ProgressEvent,
};
use wml_core::i18n::is_zh;

/// Terminal `EventSink` implementation backed by `indicatif` on `stderr`
/// (preserving clean `stdout` for piping and `--json`).
pub struct TerminalEventSink {
    silent: bool,
    color: bool,
    total_steps: AtomicUsize,
    current_step: AtomicUsize,
    started_at: Instant,
    bars: Mutex<HashMap<u64, ProgressBar>>,
}

impl TerminalEventSink {
    pub fn new(total_steps: usize, silent: bool, no_color: bool) -> Self {
        let is_tty = std::io::stderr().is_terminal();
        Self {
            silent,
            color: !silent && !no_color && is_tty,
            total_steps: AtomicUsize::new(total_steps.max(1)),
            current_step: AtomicUsize::new(0),
            started_at: Instant::now(),
            bars: Mutex::new(HashMap::new()),
        }
    }

    fn make_spinner(&self, msg: &str) -> ProgressBar {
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

    fn make_bytes_bar(&self, total_bytes: Option<u64>, label: &str) -> ProgressBar {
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
                let style =
                    ProgressStyle::with_template("  {spinner} {msg} {bytes} ({bytes_per_sec})")
                        .unwrap_or_else(|_| ProgressStyle::default_spinner());
                pb.set_style(style);
                pb.enable_steady_tick(Duration::from_millis(100));
                pb
            }
        };
        pb.set_message(truncate_label(label, 28));
        pb
    }

    fn make_batch_bar(&self, total_items: u64, title: &str) -> ProgressBar {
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
        pb.set_message(title.to_string());
        pb
    }
}

impl EventSink for TerminalEventSink {
    fn emit(&self, event: ProgressEvent) {
        match event {
            ProgressEvent::Header { title } => {
                if self.silent {
                    return;
                }
                if self.color {
                    eprintln!("\x1b[1m{title}\x1b[0m\n");
                } else {
                    eprintln!("{title}\n");
                }
            }
            ProgressEvent::SetTotalSteps { total } => {
                self.total_steps.store(total.max(1), Ordering::SeqCst);
            }
            ProgressEvent::Step { title } => {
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
            ProgressEvent::Ok { message } => {
                if self.silent {
                    return;
                }
                if self.color {
                    eprintln!("  \x1b[32m✓\x1b[0m {message}");
                } else {
                    eprintln!("  [ok] {message}");
                }
            }
            ProgressEvent::Detail { message } => {
                if self.silent {
                    return;
                }
                if self.color {
                    eprintln!("  \x1b[2m· {message}\x1b[0m");
                } else {
                    eprintln!("  - {message}");
                }
            }
            ProgressEvent::Warn { message } => {
                if self.silent {
                    return;
                }
                if self.color {
                    eprintln!("  \x1b[33m!\x1b[0m {message}");
                } else {
                    eprintln!("  [warn] {message}");
                }
            }
            ProgressEvent::Finish { summary } => {
                if self.silent {
                    return;
                }
                let elapsed = format_duration(self.started_at.elapsed());
                if is_zh() {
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
            ProgressEvent::SpinnerStart { id, message } => {
                let pb = self.make_spinner(&message);
                if let Ok(mut guard) = self.bars.lock() {
                    guard.insert(id, pb);
                }
            }
            ProgressEvent::SpinnerFinish { id } => {
                if let Ok(mut guard) = self.bars.lock() {
                    if let Some(pb) = guard.remove(&id) {
                        pb.finish_and_clear();
                    }
                }
            }
            ProgressEvent::FileProgressStart {
                id,
                label,
                total_bytes,
            } => {
                let pb = self.make_bytes_bar(total_bytes, &label);
                if let Ok(mut guard) = self.bars.lock() {
                    guard.insert(id, pb);
                }
            }
            ProgressEvent::FileProgressUpdate {
                id,
                downloaded_bytes,
                ..
            } => {
                if let Ok(guard) = self.bars.lock() {
                    if let Some(pb) = guard.get(&id) {
                        pb.set_position(downloaded_bytes);
                    }
                }
            }
            ProgressEvent::FileProgressFinish { id } => {
                if let Ok(mut guard) = self.bars.lock() {
                    if let Some(pb) = guard.remove(&id) {
                        pb.finish_and_clear();
                    }
                }
            }
            ProgressEvent::BatchStart {
                id,
                title,
                total_items,
            } => {
                let pb = self.make_batch_bar(total_items, &title);
                if let Ok(mut guard) = self.bars.lock() {
                    guard.insert(id, pb);
                }
            }
            ProgressEvent::BatchProgress {
                id,
                completed,
                downloaded_bytes,
                elapsed,
                current_label,
                ..
            } => {
                if let Ok(guard) = self.bars.lock() {
                    if let Some(pb) = guard.get(&id) {
                        let speed = format_speed(downloaded_bytes, elapsed);
                        let short = truncate_label(&current_label, 30);
                        if downloaded_bytes > 0 {
                            pb.set_message(format!(
                                "{} ({speed}) · {short}",
                                format_bytes(downloaded_bytes)
                            ));
                        } else {
                            pb.set_message(format!("verifying cache · {short}"));
                        }
                        pb.set_position(completed);
                    }
                }
            }
            ProgressEvent::BatchFinish { id } => {
                if let Ok(mut guard) = self.bars.lock() {
                    if let Some(pb) = guard.remove(&id) {
                        pb.finish_and_clear();
                    }
                }
            }
            ProgressEvent::DeviceCodePrompt {
                verification_uri,
                user_code,
            } => {
                if is_zh() {
                    eprintln!("\n请使用浏览器打开以下地址并输入一次性验证码完成 Microsoft 登录：");
                    eprintln!("  验证网址 : {verification_uri}");
                    eprintln!("  验证码   : {user_code}");
                    eprintln!("正在等待浏览器授权完成...\n");
                } else {
                    eprintln!(
                        "\nOpen the following URL in your browser and enter the code to sign in:"
                    );
                    eprintln!("  URL  : {verification_uri}");
                    eprintln!("  Code : {user_code}");
                    eprintln!("Waiting for browser authorization...\n");
                }
            }
            ProgressEvent::GameLaunching {
                instance,
                minecraft_version,
                loader,
                java_major,
            } => {
                if !self.silent {
                    eprintln!(
                        "Launching '{instance}' (Minecraft {minecraft_version}, {loader}, Java {java_major})..."
                    );
                }
            }
            ProgressEvent::GameOutput { stream, line } => {
                if !self.silent {
                    match stream {
                        GameOutputStream::Stdout => println!("{line}"),
                        GameOutputStream::Stderr => eprintln!("{line}"),
                    }
                }
            }
        }
    }
}

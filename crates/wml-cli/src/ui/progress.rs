use std::collections::{BTreeMap, HashMap};
use std::io::IsTerminal;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use indicatif::{MultiProgress, ProgressBar, ProgressDrawTarget, ProgressStyle};
use wml_core::events::{
    format_bytes, format_duration, format_eta, format_speed, truncate_label, CoreEvent,
    DownloadFailureDetail, EventSink, LogStream, NoticeLevel,
};
use wml_core::log::set_progress_stderr_bridge;

use crate::i18n::is_zh;
use crate::render::render_notice;

const SPINNER_FRAMES: &[&str] = &["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

struct ActiveBatchPanel {
    batch_id: u64,
    multi: MultiProgress,
    summary_bar: ProgressBar,
    slot_bars: Vec<ProgressBar>,
    slot_count: usize,
    total_bytes: Option<u64>,
    frame_tick: usize,
}

/// Terminal [`EventSink`] backed by `indicatif::MultiProgress` on `stderr`, rendering structured
/// [`CoreEvent`]s into a fixed-slot multi-line live progress panel while keeping `stdout` clean
/// for `--json` and protecting terminal output from tracing log collisions.
pub struct IndicatifEventSink {
    silent: bool,
    animate: bool,
    color: bool,
    verbose: u8,
    progress_slots: usize,
    total_steps: AtomicUsize,
    current_step: AtomicUsize,
    started_at: Instant,
    single_bars: Mutex<HashMap<u64, (ProgressBar, Instant)>>,
    active_batch: Mutex<Option<ActiveBatchPanel>>,
}

impl IndicatifEventSink {
    pub fn new(
        total_steps: usize,
        silent: bool,
        no_color: bool,
        progress_slots: usize,
        verbose: u8,
    ) -> Self {
        let is_tty = std::io::stderr().is_terminal();
        let animate = !silent && is_tty;
        Self {
            silent,
            animate,
            color: animate && !no_color,
            verbose,
            progress_slots: progress_slots.clamp(1, 10),
            total_steps: AtomicUsize::new(total_steps),
            current_step: AtomicUsize::new(0),
            started_at: Instant::now(),
            single_bars: Mutex::new(HashMap::new()),
            active_batch: Mutex::new(None),
        }
    }

    fn make_bytes_bar(&self, total_bytes: Option<u64>, label: &str) -> ProgressBar {
        if !self.animate {
            return ProgressBar::hidden();
        }
        let pb = match total_bytes {
            Some(len) if len > 0 => {
                let pb = ProgressBar::with_draw_target(Some(len), ProgressDrawTarget::stderr());
                let tmpl = if self.color {
                    "  {msg} [{bar:26.cyan/blue}] {percent:>3}% {bytes}/{total_bytes} ({bytes_per_sec}, ETA {eta})"
                } else {
                    "  {msg} [{bar:26}] {percent:>3}% {bytes}/{total_bytes} ({bytes_per_sec}, ETA {eta})"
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

    fn start_batch_panel(
        &self,
        batch_id: u64,
        stage_kind: &str,
        total_items: usize,
        total_bytes: Option<u64>,
        concurrency: usize,
    ) {
        if !self.animate {
            return;
        }

        let slot_count = concurrency.min(self.progress_slots).max(1);
        let multi = MultiProgress::with_draw_target(ProgressDrawTarget::stderr());

        let bar_len = total_bytes.filter(|&b| b > 0).unwrap_or(total_items.max(1) as u64);
        let summary_bar = multi.add(ProgressBar::new(bar_len));
        let summary_tmpl = if self.color {
            "  [{bar:26.cyan/blue}] {percent:>3}% · {msg}"
        } else {
            "  [{bar:26}] {percent:>3}% - {msg}"
        };
        let summary_style = ProgressStyle::with_template(summary_tmpl)
            .unwrap_or_else(|_| ProgressStyle::default_bar())
            .progress_chars("=> ");
        summary_bar.set_style(summary_style);
        summary_bar.set_message(format!(
            "{} 0/{total_items}",
            format_batch_title(stage_kind)
        ));

        let slot_style = ProgressStyle::with_template("{msg}")
            .unwrap_or_else(|_| ProgressStyle::default_spinner());
        let mut slot_bars = Vec::with_capacity(slot_count);
        for slot in 0..slot_count {
            let sb = multi.add(ProgressBar::new_spinner());
            sb.set_style(slot_style.clone());
            sb.set_message(format_idle_slot(slot, slot_count, self.color));
            slot_bars.push(sb);
        }

        // Prevent tracing WARN/INFO from smearing the live multi-line panel on stderr.
        // Logs still go to `wml.log` in full; `-v`/`-vv` prints safely via `MultiProgress::suspend`.
        if self.verbose > 0 {
            let mp_for_log = multi.clone();
            set_progress_stderr_bridge(
                true,
                Some(Arc::new(move |line: &str| {
                    let _ = mp_for_log.suspend(|| {
                        eprint!("{line}");
                    });
                })),
            );
        } else {
            set_progress_stderr_bridge(true, None);
        }

        if let Ok(mut guard) = self.active_batch.lock() {
            *guard = Some(ActiveBatchPanel {
                batch_id,
                multi,
                summary_bar,
                slot_bars,
                slot_count,
                total_bytes,
                frame_tick: 0,
            });
        }
    }

    fn clear_active_batch(&self) {
        if let Ok(mut guard) = self.active_batch.lock() {
            if let Some(panel) = guard.take() {
                for sb in panel.slot_bars {
                    sb.finish_and_clear();
                }
                panel.summary_bar.finish_and_clear();
                let _ = panel.multi.clear();
            }
        }
        set_progress_stderr_bridge(false, None);
    }

    fn println_safe(&self, line: &str) {
        if let Ok(guard) = self.active_batch.lock() {
            if let Some(panel) = guard.as_ref() {
                let _ = panel.multi.println(line);
                return;
            }
        }
        eprintln!("{line}");
    }

    fn print_batch_summary(
        &self,
        stage_kind: &str,
        downloaded_items: usize,
        cached_items: usize,
        failed_items: usize,
        total_bytes: u64,
        elapsed_ms: u64,
        failures: &[DownloadFailureDetail],
    ) {
        if self.silent {
            return;
        }
        let zh = is_zh();
        let cat = format_batch_category(stage_kind);
        let elapsed = Duration::from_millis(elapsed_ms);
        let dur_str = format_duration(elapsed);
        let bytes_str = format_bytes(total_bytes);
        let speed_str = format_speed(total_bytes, elapsed);

        let body = if failed_items > 0 {
            if zh {
                format!(
                    "{cat}: 新下载 {downloaded_items} 项 ({bytes_str}, {speed_str})，缓存命中 {cached_items} 项，失败 {failed_items} 项，耗时 {dur_str}"
                )
            } else {
                format!(
                    "{cat}: {downloaded_items} downloaded ({bytes_str}, {speed_str}), {cached_items} cached, {failed_items} failed, {dur_str}"
                )
            }
        } else if downloaded_items == 0 && cached_items > 0 {
            if zh {
                format!("{cat}: 缓存命中 {cached_items} 项（全部就绪，耗时 {dur_str}）")
            } else {
                format!("{cat}: {cached_items} cached (all up to date, {dur_str})")
            }
        } else if cached_items == 0 {
            if zh {
                format!("{cat}: 新下载 {downloaded_items} 项 ({bytes_str}, {speed_str})，耗时 {dur_str}")
            } else {
                format!("{cat}: {downloaded_items} downloaded ({bytes_str}, {speed_str}), {dur_str}")
            }
        } else if zh {
            format!(
                "{cat}: 新下载 {downloaded_items} 项 ({bytes_str}, {speed_str})，缓存命中 {cached_items} 项，耗时 {dur_str}"
            )
        } else {
            format!(
                "{cat}: {downloaded_items} downloaded ({bytes_str}, {speed_str}), {cached_items} cached, {dur_str}"
            )
        };

        if failed_items > 0 {
            if self.color {
                eprintln!("  \x1b[1;31m✗\x1b[0m {body}");
            } else {
                eprintln!("  [fail] {body}");
            }
        } else if self.color {
            eprintln!("  \x1b[32m✓\x1b[0m {body}");
        } else {
            eprintln!("  [ok] {body}");
        }

        if !failures.is_empty() {
            print_failure_details(failures, self.color);
        }
    }
}

impl Drop for IndicatifEventSink {
    fn drop(&mut self) {
        self.clear_active_batch();
    }
}

impl EventSink for IndicatifEventSink {
    fn emit(&self, event: CoreEvent) {
        match event {
            CoreEvent::StageStarted {
                step,
                total,
                code,
                params,
            } => {
                if self.silent {
                    return;
                }
                if code == "game_launching" {
                    let msg = format_stage_label(&code, &params);
                    let line = if self.color {
                        format!("\x1b[1;36m▸\x1b[0m \x1b[1m{msg}\x1b[0m")
                    } else {
                        format!("▸ {msg}")
                    };
                    self.println_safe(&line);
                    return;
                }
                let effective_step = if step > 0 {
                    self.current_step.store(step, Ordering::SeqCst);
                    step
                } else {
                    self.current_step.fetch_add(1, Ordering::SeqCst) + 1
                };
                let effective_total = if total > 0 {
                    self.total_steps.store(total, Ordering::SeqCst);
                    total
                } else {
                    self.total_steps.load(Ordering::SeqCst).max(effective_step)
                };
                let title = format_stage_label(&code, &params);
                let line = if effective_total > 0 {
                    if self.color {
                        format!(
                            "\x1b[1;36m[{effective_step}/{effective_total}]\x1b[0m \x1b[1m{title}\x1b[0m"
                        )
                    } else {
                        format!("[{effective_step}/{effective_total}] {title}")
                    }
                } else if self.color {
                    format!("\x1b[1;36m▸\x1b[0m \x1b[1m{title}\x1b[0m")
                } else {
                    format!("▸ {title}")
                };
                self.println_safe(&line);
            }
            CoreEvent::TransferProgress {
                task_id,
                label,
                downloaded_bytes,
                total_bytes,
                attempt,
                max_attempts,
                finished,
                ..
            } => {
                if !self.animate {
                    return;
                }
                if finished {
                    if let Ok(mut guard) = self.single_bars.lock() {
                        if let Some((pb, _)) = guard.remove(&task_id) {
                            pb.finish_and_clear();
                        }
                        if guard.is_empty() {
                            set_progress_stderr_bridge(false, None);
                        }
                    }
                } else if let Ok(mut guard) = self.single_bars.lock() {
                    if guard.is_empty() && self.verbose == 0 {
                        set_progress_stderr_bridge(true, None);
                    }
                    let entry = guard
                        .entry(task_id)
                        .or_insert_with(|| (self.make_bytes_bar(total_bytes, &label), Instant::now()));
                    let retry_tag = format_retry_badge(attempt, max_attempts, self.color);
                    let display = if retry_tag.is_empty() {
                        truncate_label(&label, 28)
                    } else {
                        format!("{} {retry_tag}", truncate_label(&label, 20))
                    };
                    entry.0.set_message(display);
                    entry.0.set_position(downloaded_bytes);
                }
            }
            CoreEvent::BatchStarted {
                batch_id,
                stage_kind,
                total_items,
                total_bytes,
                concurrency,
            } => {
                self.start_batch_panel(batch_id, &stage_kind, total_items, total_bytes, concurrency);
            }
            CoreEvent::WorkerSlotUpdated {
                batch_id,
                slot,
                label,
                downloaded_bytes,
                total_bytes,
                speed_bps,
                attempt,
                max_attempts,
            } => {
                if !self.animate {
                    return;
                }
                if let Ok(mut guard) = self.active_batch.lock() {
                    if let Some(panel) = guard.as_mut() {
                        if panel.batch_id == batch_id && slot < panel.slot_count {
                            panel.frame_tick = panel.frame_tick.wrapping_add(1);
                            let line = format_active_slot(
                                slot,
                                panel.slot_count,
                                &label,
                                downloaded_bytes,
                                total_bytes,
                                speed_bps,
                                attempt,
                                max_attempts,
                                panel.frame_tick,
                                self.color,
                            );
                            panel.slot_bars[slot].set_message(line);
                        }
                    }
                }
            }
            CoreEvent::WorkerSlotCleared { batch_id, slot } => {
                if !self.animate {
                    return;
                }
                if let Ok(guard) = self.active_batch.lock() {
                    if let Some(panel) = guard.as_ref() {
                        if panel.batch_id == batch_id && slot < panel.slot_count {
                            panel.slot_bars[slot].set_message(format_idle_slot(
                                slot,
                                panel.slot_count,
                                self.color,
                            ));
                        }
                    }
                }
            }
            CoreEvent::BatchProgress {
                batch_id,
                completed_items,
                total_items,
                downloaded_bytes,
                total_bytes,
                speed_bps,
                eta_secs,
                failed_items,
                retrying_items,
            } => {
                if !self.animate {
                    return;
                }
                if let Ok(mut guard) = self.active_batch.lock() {
                    if let Some(panel) = guard.as_mut() {
                        if panel.batch_id != batch_id {
                            return;
                        }
                        if total_bytes != panel.total_bytes {
                            panel.total_bytes = total_bytes;
                            if let Some(tot) = total_bytes.filter(|&b| b > 0) {
                                panel.summary_bar.set_length(tot);
                            }
                        }
                        let pos = match panel.total_bytes {
                            Some(tot) if tot > 0 => downloaded_bytes.min(tot),
                            _ => completed_items.min(total_items) as u64,
                        };
                        panel.summary_bar.set_position(pos);

                        let msg = format_batch_summary_msg(
                            completed_items,
                            total_items,
                            downloaded_bytes,
                            total_bytes,
                            speed_bps,
                            eta_secs,
                            retrying_items,
                            failed_items,
                            self.color,
                        );
                        panel.summary_bar.set_message(msg);
                    }
                }
            }
            CoreEvent::BatchFinished {
                stage_kind,
                downloaded_items,
                cached_items,
                failed_items,
                total_bytes,
                elapsed_ms,
                failures,
                ..
            } => {
                self.clear_active_batch();
                self.print_batch_summary(
                    &stage_kind,
                    downloaded_items,
                    cached_items,
                    failed_items,
                    total_bytes,
                    elapsed_ms,
                    &failures,
                );
            }
            CoreEvent::ItemCompleted { code, params } => {
                if self.silent {
                    return;
                }
                let msg = format_completed_label(&code, &params);
                let line = if self.color {
                    format!("  \x1b[32m✓\x1b[0m {msg}")
                } else {
                    format!("  [ok] {msg}")
                };
                self.println_safe(&line);
            }
            CoreEvent::Notice(notice) => {
                if self.silent {
                    return;
                }
                let msg = render_notice(&notice);
                let line = match notice.level {
                    NoticeLevel::Warning => {
                        if self.color {
                            format!("  \x1b[33m!\x1b[0m {msg}")
                        } else {
                            format!("  [warn] {msg}")
                        }
                    }
                    NoticeLevel::Info => {
                        if self.color {
                            format!("  \x1b[2m· {msg}\x1b[0m")
                        } else {
                            format!("  - {msg}")
                        }
                    }
                };
                self.println_safe(&line);
            }
            CoreEvent::DeviceCodePrompt {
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
            CoreEvent::GameLogLine { stream, line } => {
                if !self.silent {
                    match stream {
                        LogStream::Stdout => println!("{line}"),
                        LogStream::Stderr => eprintln!("{line}"),
                    }
                }
            }
            CoreEvent::Finished { code, params } => {
                if self.silent {
                    return;
                }
                let elapsed = format_duration(self.started_at.elapsed());
                let summary = format_finished_label(&code, &params);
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
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn format_batch_summary_msg(
    completed: usize,
    total: usize,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    speed_bps: u64,
    eta_secs: Option<u64>,
    retrying: usize,
    failed: usize,
    color: bool,
) -> String {
    let zh = is_zh();
    let bytes_part = match total_bytes {
        Some(tot) if tot > 0 => format!("{}/{}", format_bytes(downloaded_bytes), format_bytes(tot)),
        _ => format_bytes(downloaded_bytes),
    };
    let speed_part = format!("{}/s", format_bytes(speed_bps));
    let eta_part = match eta_secs {
        Some(secs) => format!("ETA {}", format_eta(secs)),
        None => "ETA --:--".to_string(),
    };

    let mut out = format!("{completed}/{total} · {bytes_part} · {speed_part} · {eta_part}");
    if retrying > 0 {
        let tag = if zh {
            format!("重试 {retrying}")
        } else {
            format!("retry {retrying}")
        };
        if color {
            out.push_str(&format!(" · \x1b[33m{tag}\x1b[0m"));
        } else {
            out.push_str(&format!(" · {tag}"));
        }
    }
    if failed > 0 {
        let tag = if zh {
            format!("失败 {failed}")
        } else {
            format!("fail {failed}")
        };
        if color {
            out.push_str(&format!(" · \x1b[31m{tag}\x1b[0m"));
        } else {
            out.push_str(&format!(" · {tag}"));
        }
    }
    out
}

fn slot_branch(slot: usize, slot_count: usize) -> &'static str {
    if slot + 1 >= slot_count {
        "└─"
    } else {
        "├─"
    }
}

fn format_idle_slot(slot: usize, slot_count: usize, color: bool) -> String {
    let branch = slot_branch(slot, slot_count);
    let lbl = if is_zh() { "(等待任务)" } else { "(idle)" };
    if color {
        format!("  \x1b[2m{branch} {lbl}\x1b[0m")
    } else {
        format!("  {branch} {lbl}")
    }
}

#[allow(clippy::too_many_arguments)]
fn format_active_slot(
    slot: usize,
    slot_count: usize,
    label: &str,
    downloaded_bytes: u64,
    total_bytes: Option<u64>,
    speed_bps: u64,
    attempt: u32,
    max_attempts: u32,
    frame_tick: usize,
    color: bool,
) -> String {
    let branch = slot_branch(slot, slot_count);
    let short_name = truncate_label(label, 26);
    let speed_str = format!("{}/s", format_bytes(speed_bps));
    let retry_badge = format_retry_badge(attempt, max_attempts, color);

    let progress_part = match total_bytes {
        Some(tot) if tot > 0 => {
            let mini = render_mini_bar(downloaded_bytes, tot, 10, color);
            format!(
                "{mini} {}/{} {}",
                format_bytes(downloaded_bytes),
                format_bytes(tot),
                speed_str
            )
        }
        _ => {
            let spin = SPINNER_FRAMES[frame_tick % SPINNER_FRAMES.len()];
            format!("{spin} {} {}", format_bytes(downloaded_bytes), speed_str)
        }
    };

    let branch_fmt = if color {
        format!("\x1b[2m{branch}\x1b[0m")
    } else {
        branch.to_string()
    };

    if retry_badge.is_empty() {
        format!("  {branch_fmt} {short_name:<26} {progress_part}")
    } else {
        format!("  {branch_fmt} {short_name:<26} {progress_part} {retry_badge}")
    }
}

fn render_mini_bar(done: u64, total: u64, width: usize, color: bool) -> String {
    let ratio = (done as f64 / total.max(1) as f64).clamp(0.0, 1.0);
    let filled = (ratio * width as f64).round() as usize;
    let filled = filled.min(width);
    let empty = width - filled;
    if color {
        format!(
            "[\x1b[36m{}\x1b[2m{}\x1b[0m]",
            "█".repeat(filled),
            "░".repeat(empty)
        )
    } else {
        format!("[{}{}]", "=".repeat(filled), " ".repeat(empty))
    }
}

fn format_retry_badge(attempt: u32, max_attempts: u32, color: bool) -> String {
    if attempt <= 1 {
        return String::new();
    }
    let text = if is_zh() {
        format!("(重试 {attempt}/{max_attempts})")
    } else {
        format!("(retry {attempt}/{max_attempts})")
    };
    if color {
        format!("\x1b[33m{text}\x1b[0m")
    } else {
        text
    }
}

/// Prints every final download failure in full (label, URL, attempt count, complete error reason)
/// after the live progress panel has been cleared, ensuring zero truncation or log collision.
fn print_failure_details(failures: &[DownloadFailureDetail], color: bool) {
    let zh = is_zh();
    let header = if zh {
        format!("下载失败明细（共 {} 项）：", failures.len())
    } else {
        format!("Download failure details ({} item(s)):", failures.len())
    };
    if color {
        eprintln!("\n  \x1b[1;31m{header}\x1b[0m");
    } else {
        eprintln!("\n  {header}");
    }
    for (idx, item) in failures.iter().enumerate() {
        let num = idx + 1;
        if color {
            eprintln!("  \x1b[1;31m[{num}]\x1b[0m \x1b[1m{}\x1b[0m", item.label);
        } else {
            eprintln!("  [{num}] {}", item.label);
        }
        if zh {
            eprintln!("      URL    : {}", item.url);
            eprintln!("      尝试   : {} 次", item.attempts);
            eprintln!("      原因   : {}", item.error.detail);
        } else {
            eprintln!("      URL      : {}", item.url);
            eprintln!("      Attempts : {}", item.attempts);
            eprintln!("      Reason   : {}", item.error.detail);
        }
    }
    eprintln!();
}

fn param<'a>(params: &'a BTreeMap<String, String>, key: &str) -> &'a str {
    params.get(key).map(String::as_str).unwrap_or("")
}

fn format_batch_title(code: &str) -> &'static str {
    let zh = is_zh();
    match (code, zh) {
        ("download_libraries", true) => "下载依赖库",
        ("download_libraries", false) => "Libraries",
        ("download_assets", true) => "下载游戏资源",
        ("download_assets", false) => "Assets",
        ("download_java_runtime", true) => "下载 Java 运行时",
        ("download_java_runtime", false) => "Java runtime",
        ("download_loader_tools", true) => "下载加载器工具",
        ("download_loader_tools", false) => "Loader tools",
        ("download_modpack_files", true) => "下载整合包文件",
        ("download_modpack_files", false) => "Modpack files",
        ("download_mods", true) => "下载 Mod 文件",
        ("download_mods", false) => "Mods",
        ("update_mods", true) => "更新 Mod 文件",
        ("update_mods", false) => "Mod updates",
        ("download_resourcepacks", true) => "下载材质包",
        ("download_resourcepacks", false) => "Resource packs",
        ("download_shaders", true) => "下载光影包",
        ("download_shaders", false) => "Shader packs",
        (_, true) => "下载文件",
        (_, false) => "Files",
    }
}

fn format_batch_category(stage_kind: &str) -> &'static str {
    let zh = is_zh();
    match (stage_kind, zh) {
        ("download_libraries" | "libraries", true) => "依赖库",
        ("download_libraries" | "libraries", false) => "Libraries",
        ("download_assets" | "assets", true) => "游戏资源",
        ("download_assets" | "assets", false) => "Assets",
        ("download_java_runtime" | "java_runtime", true) => "Java 运行时",
        ("download_java_runtime" | "java_runtime", false) => "Java runtime",
        ("download_loader_tools" | "loader_tools", true) => "加载器工具",
        ("download_loader_tools" | "loader_tools", false) => "Loader tools",
        ("download_modpack_files" | "modpack_files", true) => "整合包文件",
        ("download_modpack_files" | "modpack_files", false) => "Modpack files",
        ("download_mods" | "mods", true) => "Mod",
        ("download_mods" | "mods", false) => "Mods",
        ("update_mods" | "mod_updates", true) => "Mod 更新",
        ("update_mods" | "mod_updates", false) => "Mod updates",
        ("download_resourcepacks" | "resourcepacks", true) => "材质包",
        ("download_resourcepacks" | "resourcepacks", false) => "Resource packs",
        ("download_shaders" | "shaderpacks", true) => "光影包",
        ("download_shaders" | "shaderpacks", false) => "Shader packs",
        (_, true) => "文件下载",
        (_, false) => "Downloads",
    }
}

fn format_stage_label(code: &str, params: &BTreeMap<String, String>) -> String {
    let zh = is_zh();
    match code {
        "fetch_manifest" => {
            let ver = param(params, "version");
            if zh {
                if ver.is_empty() {
                    "获取 Minecraft 版本清单与元数据".into()
                } else {
                    format!("获取 Minecraft {ver} 版本清单与元数据")
                }
            } else if ver.is_empty() {
                "Fetching Minecraft version manifest & metadata".into()
            } else {
                format!("Fetching Minecraft {ver} manifest & metadata")
            }
        }
        "download_client_jar" => {
            if zh {
                "下载 Minecraft 客户端 JAR".into()
            } else {
                "Downloading Minecraft client JAR".into()
            }
        }
        "install_loader" => {
            let loader = param(params, "loader");
            if zh {
                format!("安装 {loader} 加载器")
            } else {
                format!("Installing {loader} loader")
            }
        }
        "upgrade_loader" => {
            let loader = param(params, "loader");
            let ver = param(params, "version");
            if zh {
                format!("升级 {loader} 加载器至 {ver}")
            } else {
                format!("Upgrading {loader} loader to {ver}")
            }
        }
        "download_libraries" => {
            let count = param(params, "count");
            if zh {
                format!("下载依赖库 ({count} 个文件)")
            } else {
                format!("Downloading libraries ({count} files)")
            }
        }
        "extract_natives" => {
            if zh {
                "解压原生运行库 (natives)".into()
            } else {
                "Extracting native libraries".into()
            }
        }
        "download_assets" => {
            if zh {
                "下载游戏资源文件 (assets)".into()
            } else {
                "Downloading game assets".into()
            }
        }
        "finalize_instance" => {
            if zh {
                "写入实例配置与元数据".into()
            } else {
                "Finalizing instance configuration".into()
            }
        }
        "fetch_java_catalog" => {
            let comp = param(params, "component");
            if zh {
                format!("获取 Mojang 官方 Java 运行时清单 ({comp})")
            } else {
                format!("Fetching official Mojang Java runtime catalog ({comp})")
            }
        }
        "download_java_runtime" => {
            let count = param(params, "count");
            if zh {
                format!("下载并校验官方 Java 运行时 ({count} 个文件)")
            } else {
                format!("Downloading & verifying official Java runtime ({count} files)")
            }
        }
        "finalize_java_runtime" => {
            if zh {
                "配置 Java 运行时权限与符号链接".into()
            } else {
                "Finalizing Java runtime permissions & links".into()
            }
        }
        "run_loader_processor" => {
            let proc = param(params, "processor");
            if zh {
                format!("运行加载器处理器: {proc}")
            } else {
                format!("Running loader processor: {proc}")
            }
        }
        "extract_modpack" => {
            if zh {
                "解压归档并识别整合包格式".into()
            } else {
                "Extracting archive & detecting modpack format".into()
            }
        }
        "download_modpack_files" => {
            let count = param(params, "count");
            if zh {
                format!("下载整合包文件 ({count} 个)")
            } else {
                format!("Downloading modpack files ({count} files)")
            }
        }
        "apply_overrides" => {
            if zh {
                "应用整合包覆盖文件 (overrides)".into()
            } else {
                "Applying modpack overrides".into()
            }
        }
        "game_launching" => {
            let inst = param(params, "instance");
            let mc = param(params, "minecraft_version");
            let loader = param(params, "loader");
            let java = param(params, "java_major");
            if zh {
                format!("正在启动实例 '{inst}' (Minecraft {mc}, {loader}, Java {java})...")
            } else {
                format!("Launching '{inst}' (Minecraft {mc}, {loader}, Java {java})...")
            }
        }
        other => other.to_string(),
    }
}

fn format_completed_label(code: &str, params: &BTreeMap<String, String>) -> String {
    let zh = is_zh();
    match code {
        "instance_preregistered" => {
            let ver = param(params, "version");
            let java = param(params, "java_major");
            let inst = param(params, "instance");
            let id = param(params, "id");
            if zh {
                format!("已解析 Minecraft {ver} (需要 Java {java}+，实例 '{inst}' [ID: {id}])")
            } else {
                format!("Resolved Minecraft {ver} (Java {java}+ required, instance '{inst}' [ID: {id}])")
            }
        }
        "instance_resumed" => {
            let ver = param(params, "version");
            let inst = param(params, "instance");
            let id = param(params, "id");
            if zh {
                format!("已解析 Minecraft {ver}，继续修复未完成实例 '{inst}' [ID: {id}]")
            } else {
                format!("Resolved Minecraft {ver}, resuming incomplete instance '{inst}' [ID: {id}]")
            }
        }
        "file_downloaded" => {
            let file = param(params, "file");
            let bytes = param(params, "bytes");
            let speed = param(params, "speed");
            if zh {
                format!("已下载 {file} ({bytes}, {speed})")
            } else {
                format!("Downloaded {file} ({bytes}, {speed})")
            }
        }
        "file_cached" => {
            let file = param(params, "file");
            let bytes = param(params, "bytes");
            if zh {
                format!("复用已校验缓存 {file} ({bytes})")
            } else {
                format!("Using verified cache {file} ({bytes})")
            }
        }
        "loader_profile_resolved" => {
            let loader = param(params, "loader");
            let ver = param(params, "version");
            let libs = param(params, "libraries");
            if zh {
                format!("已解析 {loader} {ver} ({libs} 个加载器依赖)")
            } else {
                format!("Resolved {loader} {ver} ({libs} loader libraries)")
            }
        }
        "legacy_forge_installed" => {
            let loader = param(params, "loader");
            if zh {
                format!("已安装传统 {loader} 通用 JAR")
            } else {
                format!("Installed legacy {loader} universal JAR")
            }
        }
        "loader_processors_done" => {
            let executed = param(params, "executed");
            let skipped = param(params, "skipped");
            let java = param(params, "java");
            if zh {
                format!("处理器完成: 执行 {executed} 个，复用缓存 {skipped} 个 (Java {java})")
            } else {
                format!("Processors complete: {executed} ran, {skipped} cached (Java {java})")
            }
        }
        "extracted_natives" => {
            let count: usize = param(params, "count").parse().unwrap_or(0);
            let path = param(params, "path");
            if count > 0 {
                if zh {
                    format!("已解压 {count} 个原生库文件至 {path}")
                } else {
                    format!("Extracted {count} native files to {path}")
                }
            } else if zh {
                "当前平台无需额外解压原生库文件".into()
            } else {
                "No separate native binaries required on this platform".into()
            }
        }
        "mapped_virtual_assets" => {
            let path = param(params, "path");
            if zh {
                format!("已映射传统虚拟资源至 {path}")
            } else {
                format!("Mapped legacy virtual assets to {path}")
            }
        }
        "mapped_pre16_resources" => {
            let path = param(params, "path");
            if zh {
                format!("已映射 pre-1.6 资源至 {path}")
            } else {
                format!("Mapped pre-1.6 resources to {path}")
            }
        }
        "java_runtime_resolved" => {
            let comp = param(params, "component");
            let ver = param(params, "version");
            let plat = param(params, "platform");
            if zh {
                format!("已解析官方运行时 {comp} ({ver}, 平台: {plat})")
            } else {
                format!("Resolved official runtime {comp} ({ver}, platform: {plat})")
            }
        }
        "modpack_detected" => {
            let kind = param(params, "kind");
            let fmt = param(params, "format");
            if zh {
                format!("已识别 {kind} 整合包 ({fmt})")
            } else {
                format!("Detected {kind} modpack ({fmt} archive)")
            }
        }
        "overrides_applied" => {
            let count = param(params, "count");
            if zh {
                format!("已应用 {count} 个覆盖文件")
            } else {
                format!("Applied {count} override files")
            }
        }
        "curseforge_modrinth_fallback" => {
            let count = param(params, "count");
            if zh {
                format!("已通过 Modrinth 官方源自动匹配 {count} 个 CurseForge 受限 Mod")
            } else {
                format!("Matched {count} CurseForge-restricted mod(s) via official Modrinth SHA-1")
            }
        }
        "pending_mods_imported" => {
            let count = param(params, "count");
            if zh {
                format!("已从系统下载目录自动校验并归位 {count} 个待补充 Mod")
            } else {
                format!("Auto-imported {count} pending mod(s) from Downloads folder")
            }
        }
        other => other.to_string(),
    }
}

fn format_finished_label(code: &str, params: &BTreeMap<String, String>) -> String {
    let zh = is_zh();
    match code {
        "instance_saved_default" => {
            let inst = param(params, "instance");
            let id = param(params, "id");
            if zh {
                format!("实例 '{inst}' (ID: {id}) 已安装并设为默认实例")
            } else {
                format!("Instance '{inst}' (ID: {id}) installed and set as default")
            }
        }
        "instance_saved" => {
            let inst = param(params, "instance");
            let id = param(params, "id");
            if zh {
                format!("实例 '{inst}' (ID: {id}) 已安装就绪")
            } else {
                format!("Instance '{inst}' (ID: {id}) installed")
            }
        }
        "java_runtime_ready" => {
            let comp = param(params, "component");
            let ver = param(params, "version");
            if zh {
                format!("官方 Java 运行时 '{comp}' (Java {ver}) 已就绪")
            } else {
                format!("Official Java runtime '{comp}' (Java {ver}) ready")
            }
        }
        other => other.to_string(),
    }
}

use std::collections::{BTreeMap, HashMap};
use std::io::IsTerminal;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use indicatif::{ProgressBar, ProgressDrawTarget, ProgressStyle};
use wml_core::events::{
    format_bytes, format_duration, format_speed, truncate_label, CoreEvent, EventSink, LogStream,
    NoticeLevel,
};

use crate::i18n::is_zh;
use crate::render::render_notice;

/// Terminal [`EventSink`] backed by `indicatif` on `stderr`, rendering structured [`CoreEvent`]s
/// into localized Chinese/English progress output while keeping `stdout` clean for `--json`.
pub struct IndicatifEventSink {
    silent: bool,
    color: bool,
    total_steps: AtomicUsize,
    current_step: AtomicUsize,
    started_at: Instant,
    bars: Mutex<HashMap<u64, (ProgressBar, Instant)>>,
}

impl IndicatifEventSink {
    pub fn new(total_steps: usize, silent: bool, no_color: bool) -> Self {
        let is_tty = std::io::stderr().is_terminal();
        Self {
            silent,
            color: !silent && !no_color && is_tty,
            total_steps: AtomicUsize::new(total_steps),
            current_step: AtomicUsize::new(0),
            started_at: Instant::now(),
            bars: Mutex::new(HashMap::new()),
        }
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
                    if self.color {
                        eprintln!("\x1b[1;36m▸\x1b[0m \x1b[1m{msg}\x1b[0m");
                    } else {
                        eprintln!("▸ {msg}");
                    }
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
                if effective_total > 0 {
                    if self.color {
                        eprintln!(
                            "\x1b[1;36m[{effective_step}/{effective_total}]\x1b[0m \x1b[1m{title}\x1b[0m"
                        );
                    } else {
                        eprintln!("[{effective_step}/{effective_total}] {title}");
                    }
                } else if self.color {
                    eprintln!("\x1b[1;36m▸\x1b[0m \x1b[1m{title}\x1b[0m");
                } else {
                    eprintln!("▸ {title}");
                }
            }
            CoreEvent::TransferProgress {
                task_id,
                label,
                downloaded_bytes,
                total_bytes,
                finished,
            } => {
                if finished {
                    if let Ok(mut guard) = self.bars.lock() {
                        if let Some((pb, _)) = guard.remove(&task_id) {
                            pb.finish_and_clear();
                        }
                    }
                } else if let Ok(mut guard) = self.bars.lock() {
                    let entry = guard
                        .entry(task_id)
                        .or_insert_with(|| (self.make_bytes_bar(total_bytes, &label), Instant::now()));
                    entry.0.set_position(downloaded_bytes);
                }
            }
            CoreEvent::BatchProgress {
                task_id,
                code,
                completed,
                total,
                downloaded_bytes,
                current_label,
                finished,
                ..
            } => {
                if finished {
                    if let Ok(mut guard) = self.bars.lock() {
                        if let Some((pb, _)) = guard.remove(&task_id) {
                            pb.finish_and_clear();
                        }
                    }
                } else if let Ok(mut guard) = self.bars.lock() {
                    let title = format_batch_title(&code);
                    let entry = guard
                        .entry(task_id)
                        .or_insert_with(|| (self.make_batch_bar(total as u64, title), Instant::now()));
                    if !current_label.is_empty() {
                        let speed = format_speed(downloaded_bytes, entry.1.elapsed());
                        let short = truncate_label(&current_label, 30);
                        if downloaded_bytes > 0 {
                            entry.0.set_message(format!(
                                "{} ({speed}) · {short}",
                                format_bytes(downloaded_bytes)
                            ));
                        } else {
                            let tag = if is_zh() { "校验缓存" } else { "cached" };
                            entry.0.set_message(format!("{tag} · {short}"));
                        }
                    }
                    entry.0.set_position(completed as u64);
                }
            }
            CoreEvent::ItemCompleted { code, params } => {
                if self.silent {
                    return;
                }
                let msg = format_completed_label(&code, &params);
                if self.color {
                    eprintln!("  \x1b[32m✓\x1b[0m {msg}");
                } else {
                    eprintln!("  [ok] {msg}");
                }
            }
            CoreEvent::Notice(notice) => {
                if self.silent {
                    return;
                }
                let msg = render_notice(&notice);
                match notice.level {
                    NoticeLevel::Warning => {
                        if self.color {
                            eprintln!("  \x1b[33m!\x1b[0m {msg}");
                        } else {
                            eprintln!("  [warn] {msg}");
                        }
                    }
                    NoticeLevel::Info => {
                        if self.color {
                            eprintln!("  \x1b[2m· {msg}\x1b[0m");
                        } else {
                            eprintln!("  - {msg}");
                        }
                    }
                }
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

fn param<'a>(params: &'a BTreeMap<String, String>, key: &str) -> &'a str {
    params.get(key).map(String::as_str).unwrap_or("")
}

fn format_batch_title(code: &str) -> &'static str {
    let zh = is_zh();
    match (code, zh) {
        ("download_libraries", true) => "下载依赖库",
        ("download_libraries", false) => "Downloading libraries",
        ("download_assets", true) => "下载游戏资源",
        ("download_assets", false) => "Downloading assets",
        ("download_java_runtime", true) => "下载 Java 运行时",
        ("download_java_runtime", false) => "Downloading Java runtime",
        ("download_loader_tools", true) => "下载加载器工具",
        ("download_loader_tools", false) => "Downloading loader tools",
        ("download_modpack_files", true) => "下载整合包文件",
        ("download_modpack_files", false) => "Downloading modpack files",
        ("download_mods", true) => "下载 Mod 文件",
        ("download_mods", false) => "Downloading mods",
        ("update_mods", true) => "更新 Mod 文件",
        ("update_mods", false) => "Updating mods",
        ("download_resourcepacks", true) => "下载材质包",
        ("download_resourcepacks", false) => "Downloading resource packs",
        ("download_shaders", true) => "下载光影包",
        ("download_shaders", false) => "Downloading shader packs",
        (_, true) => "下载文件",
        (_, false) => "Downloading files",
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
        "batch_download" => {
            let cat = match (param(params, "category"), zh) {
                ("libraries", true) => "依赖库",
                ("libraries", false) => "Libraries",
                ("assets", true) => "游戏资源",
                ("assets", false) => "Assets",
                ("java_runtime", true) => "Java 运行时",
                ("java_runtime", false) => "Java runtime",
                ("loader_tools", true) => "加载器工具",
                ("loader_tools", false) => "Loader tools",
                ("modpack_files", true) => "整合包文件",
                ("modpack_files", false) => "Modpack files",
                ("mods", true) => "Mod",
                ("mods", false) => "Mods",
                ("mod_updates", true) => "Mod 更新",
                ("mod_updates", false) => "Mod updates",
                ("resourcepacks", true) => "材质包",
                ("resourcepacks", false) => "Resource packs",
                ("shaderpacks", true) => "光影包",
                ("shaderpacks", false) => "Shader packs",
                (other, _) => other,
            };
            let total: usize = param(params, "total").parse().unwrap_or(0);
            let dl: usize = param(params, "downloaded").parse().unwrap_or(0);
            let cached: usize = param(params, "cached").parse().unwrap_or(0);
            let bytes = param(params, "bytes");
            let speed = param(params, "speed");
            if total == 0 {
                if zh {
                    format!("{cat}: 无需下载")
                } else {
                    format!("{cat}: nothing to download")
                }
            } else if dl == 0 {
                if zh {
                    format!("{cat}: 已命中缓存 {cached} 个（全部就绪）")
                } else {
                    format!("{cat}: {cached} cached (up to date)")
                }
            } else if cached == 0 {
                if zh {
                    format!("{cat}: 新下载 {dl} 个 ({bytes}, {speed})")
                } else {
                    format!("{cat}: {dl} downloaded ({bytes}, {speed})")
                }
            } else if zh {
                format!("{cat}: 新下载 {dl} 个 ({bytes}, {speed})，复用缓存 {cached} 个")
            } else {
                format!("{cat}: {dl} downloaded ({bytes}, {speed}), {cached} cached")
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

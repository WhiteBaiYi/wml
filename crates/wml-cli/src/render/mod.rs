use std::path::PathBuf;

use serde::Serialize;
use wml_core::auth::{AccountSummary, CredentialBackend};
use wml_core::cfg::{Config, InstanceConfig};
use wml_core::inst::{
    AddContentPacksOutcome, AddModOutcome, ContentPackEntry, ContentPackKind, InstallState,
    InstalledMod, Instance, InstanceContentCounts, LoaderKind, LoaderUpgradeCheck,
    LoaderUpgradeOutcome, ManualCurseForgeMod, ModUpdateStatus, MrpackExportReport,
    PendingModsReport, ServerEntry, WorldInfo,
};
use wml_core::java::{DiscoveredJava, JavaSource, ManagedRuntimeRecord};
use wml_core::log::{LogCleanReport, LogEntry};
use wml_core::protocol::{CoreError, CoreNotice, CoreResponse, ErrorCode, NoticeLevel};
use wml_core::tools::{BannerInfo, DoctorCheckStatus, DoctorReport};

use crate::i18n::{is_zh, tr};
use crate::ui::style::{
    format_epoch_ms, format_local_dt, format_size_human, pad_display_width, Theme,
};

/// Implemented by every command response payload so `wml-cli` renders beautiful bilingual
/// human-readable output while `--json` directly serializes `CoreResponse<T>` without conversion.
pub trait HumanRender {
    fn render_human(&self, theme: &Theme);
}

/// Emits a [`CoreResponse<T>`]:
/// - When `json == true`, prints `serde_json::to_string_pretty(resp)` directly to `stdout`.
/// - When `json == false` and `!quiet`, renders via [`HumanRender`] plus any structured notices.
pub fn emit_response<T: Serialize + HumanRender>(
    resp: &CoreResponse<T>,
    json: bool,
    quiet: bool,
    no_color: bool,
) {
    if json {
        if let Ok(s) = serde_json::to_string_pretty(resp) {
            println!("{s}");
        }
        return;
    }
    if quiet {
        return;
    }
    let theme = Theme::stdout(no_color);
    resp.data.render_human(&theme);
    for notice in &resp.notices {
        let text = render_notice(notice);
        match notice.level {
            NoticeLevel::Warning => eprintln!("{} {text}", theme.bold_yellow("!")),
            NoticeLevel::Info => eprintln!("{} {text}", theme.dim("·")),
        }
    }
}

/// Renders a structured [`CoreNotice`] into localized Chinese or English text.
pub fn render_notice(notice: &CoreNotice) -> String {
    let zh = is_zh();
    let get = |k: &str| notice.params.get(k).map(String::as_str).unwrap_or("");
    match notice.code.as_str() {
        "keyring_fallback_encrypted_file" => {
            let path = get("path");
            if zh {
                format!(
                    "系统凭据库不可用，已自动降级为 ChaCha20-Poly1305 加密文件存储（{path}），不会明文保存任何令牌。"
                )
            } else {
                format!(
                    "System keyring unavailable; credentials are encrypted with ChaCha20-Poly1305 at '{path}' (never plaintext)."
                )
            }
        }
        "java_auto_download_fallback" => {
            let comp = get("component");
            let ver = get("version");
            let path = get("path");
            if zh {
                format!("官方 Java ({comp}) 自动下载失败，已回退使用本机 Java {ver} ({path})")
            } else {
                format!(
                    "Auto-download of official Java ({comp}) failed; falling back to local Java {ver} ({path})"
                )
            }
        }
        "mrpack_local_files_skipped" => {
            let count = get("count");
            if zh {
                format!(
                    "已跳过 {count} 个未追踪的本地 Mod/资源包；如需一并打包进 overrides/ 请添加 `--include-local`。"
                )
            } else {
                format!(
                    "Skipped {count} untracked local mod/pack file(s); pass `--include-local` to bundle them into overrides/."
                )
            }
        }
        "curseforge_manual_mods" => {
            let count = get("count");
            let mods_dir = get("mods_dir");
            if zh {
                format!(
                    "未检测到 CurseForge API Key，已跳过 {count} 个 CurseForge Mod（基础游戏、加载器与覆盖文件已安装）。请使用官方 Release，或设置 WML_CURSEFORGE_API_KEY / `wml c s curseforge_api_key <KEY>` 后重跑 `--force`，或手动放入 '{mods_dir}'。"
                )
            } else {
                format!(
                    "CurseForge API key not configured; skipped {count} mod(s) (base game, loader & overrides installed). Use an official Release, set WML_CURSEFORGE_API_KEY / `wml c s curseforge_api_key <KEY>` and re-run with `--force`, or place JARs in '{mods_dir}'."
                )
            }
        }
        "curseforge_restricted_mods" => {
            let count = get("count");
            if zh {
                format!(
                    "有 {count} 个 Mod 作者禁用了第三方分发权限，需要通过浏览器完成补充下载（WML 将引导打开并自动校验归位）。"
                )
            } else {
                format!(
                    "{count} mod(s) disabled third-party distribution and need browser download (WML will guide & auto-import them)."
                )
            }
        }
        "assets_not_required" => {
            if zh {
                "该版本无需额外资源索引".into()
            } else {
                "No asset index required for this version".into()
            }
        }
        "loader_version_selected" => {
            let loader = get("loader");
            let ver = get("version");
            if zh {
                format!("已选择 {loader} 版本 {ver}")
            } else {
                format!("Selected {loader} version {ver}")
            }
        }
        "download_rescue_retry" => {
            let count = get("count");
            let conc = get("concurrency");
            if zh {
                format!("首轮有 {count} 项下载失败，正在降并发至 {conc} 线程进行补下重试...")
            } else {
                format!("{count} item(s) failed in pass 1; retrying at reduced concurrency ({conc})...")
            }
        }
        "run_loader_processor" => {
            let idx = get("index");
            let total = get("total");
            let proc = get("processor");
            if zh {
                format!("运行加载器处理器 ({idx}/{total}): {proc}")
            } else {
                format!("Running loader processor ({idx}/{total}): {proc}")
            }
        }
        "fetch_java_catalog" => {
            let comp = get("component");
            if zh {
                format!("获取 Mojang 官方 Java 运行时清单 ({comp})")
            } else {
                format!("Fetching official Mojang Java runtime catalog ({comp})")
            }
        }
        other => other.to_string(),
    }
}

/// Renders a [`CoreError`] to `stderr`:
/// - In `--json` mode, serializes [`CoreError`] directly with zero schema transformation.
/// - In human mode, renders localized error detail + actionable repair hint.
pub fn emit_core_error(err: &CoreError, suggestion: Option<&str>, json: bool, no_color: bool) {
    if json {
        if let Ok(s) = serde_json::to_string_pretty(err) {
            eprintln!("{s}");
        }
        return;
    }
    let theme = Theme::stdout(no_color);
    let prefix = if is_zh() { "错误" } else { "error" };
    eprintln!("{}: {}", theme.bold_red(prefix), err.detail);
    let hint = suggestion
        .map(str::to_string)
        .or_else(|| core_error_hint(err));
    if let Some(h) = hint {
        let hint_lbl = if is_zh() { "提示" } else { "hint" };
        eprintln!("{}: {h}", theme.bold_yellow(hint_lbl));
    }
}

pub fn core_error_hint(err: &CoreError) -> Option<String> {
    let zh = is_zh();
    let get = |k: &str| err.params.get(k).map(String::as_str).unwrap_or("");
    match err.code {
        ErrorCode::AuthRequired => Some(
            tr(
                "Run `wml auth login` (or `wml a li`) to sign in with an official Microsoft account.",
                "请运行 `wml auth login`（或简写 `wml a li`）登录官方 Microsoft 正版账号。",
            )
            .into(),
        ),
        ErrorCode::OwnershipNotVerified => Some(
            tr(
                "Ensure this Microsoft account owns Minecraft: Java Edition and has created a profile at minecraft.net.",
                "请确认该 Microsoft 账号已购买 Minecraft: Java Edition 并在 minecraft.net 创建了游戏档案。",
            )
            .into(),
        ),
        ErrorCode::ClientIdMissing => Some(
            tr(
                "Official releases embed an approved Client ID. For source builds/forks, set WML_MSA_CLIENT_ID or run `wml cfg set msa_client_id <CLIENT_ID>`.",
                "官方 Release 已内置获批 Client ID；源码自编译或 Fork 请设置 WML_MSA_CLIENT_ID 或运行 `wml cfg set msa_client_id <CLIENT_ID>`。",
            )
            .into(),
        ),
        ErrorCode::NoSelectedInstance => Some(
            tr(
                "Run `wml inst add latest --select` to install an instance, or `wml inst use <target>` to select one.",
                "运行 `wml inst add latest --select` 安装实例，或运行 `wml inst use <目标>` 设置默认实例。",
            )
            .into(),
        ),
        ErrorCode::InstanceNotFound => Some(
            tr(
                "Run `wml inst ls` (or `wml i ls`) to view installed instances, IDs, and aliases.",
                "运行 `wml inst ls`（或简写 `wml i ls`）查看已安装实例、数字 ID 与别名。",
            )
            .into(),
        ),
        ErrorCode::InstanceAlreadyExists => Some(
            tr(
                "Use `--name <other>` for a separate instance, or `--force` to overwrite.",
                "请使用 `--name <新名称>` 指定其它实例名，或添加 `--force` 覆盖重装。",
            )
            .into(),
        ),
        ErrorCode::VersionNotFound => Some(
            tr(
                "Run `wml inst search` (or `wml i q`) to inspect available Minecraft versions.",
                "运行 `wml inst search`（或简写 `wml i q`）查询官方可用 Minecraft 版本。",
            )
            .into(),
        ),
        ErrorCode::JavaNotFound => Some(
            tr(
                "Install Java 17/21 or run `wml java add 21` (or `wml j a 21`) to download an official Mojang runtime.",
                "请安装本机 Java 17/21，或运行 `wml java add 21`（简写 `wml j a 21`）下载官方运行时。",
            )
            .into(),
        ),
        ErrorCode::InvalidJava => Some(
            tr(
                "Run `wml java ls` to see detected runtimes, or set one with `wml java use <spec>`.",
                "运行 `wml java ls` 查看可用运行时，或运行 `wml java use <版本或路径>` 更改默认 Java。",
            )
            .into(),
        ),
        ErrorCode::GameCrashed => {
            let bundle = get("bundle_path");
            if !bundle.is_empty() {
                Some(if zh {
                    format!("已自动打包崩溃诊断包: {bundle}；也可运行 `wml log ex` 手动导出。")
                } else {
                    format!("Crash bundle saved to '{bundle}'. You can also run `wml log ex`.")
                })
            } else {
                Some(
                    tr(
                        "Run `wml log ex` to export a diagnostic bundle.",
                        "运行 `wml log ex` 导出诊断日志压缩包。",
                    )
                    .into(),
                )
            }
        }
        ErrorCode::NetworkError | ErrorCode::HttpStatus => Some(
            tr(
                "Check your network/proxy connection and retry. WML strictly uses official Mojang/Modrinth endpoints.",
                "请检查网络连接或代理设置后重试。WML 严格使用官方 Mojang / Modrinth 下载源。",
            )
            .into(),
        ),
        _ => None,
    }
}

// ── Shared / Tools DTOs ──────────────────────────────────────────────────────

impl HumanRender for BannerInfo {
    fn render_human(&self, theme: &Theme) {
        println!();
        for line in &self.ascii_art {
            println!("  {}", theme.bold_cyan(line));
        }
        println!();
        println!(
            "  {}  {}",
            theme.bold(&format!("WML v{}", self.version)),
            theme.dim(&format!(
                "({}/{}) · Pure-Rust CLI Minecraft Launcher",
                self.os, self.arch
            ))
        );
        println!();
    }
}

impl HumanRender for DoctorReport {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{}",
            theme.section(if zh {
                "WML 环境健康诊断 (Doctor)"
            } else {
                "WML Environment Diagnostics (Doctor)"
            })
        );
        for check in &self.checks {
            let badge = match check.status {
                DoctorCheckStatus::Pass => theme.bold_green(if zh { "[通过]" } else { "[PASS]" }),
                DoctorCheckStatus::Warn => theme.bold_yellow(if zh { "[警告]" } else { "[WARN]" }),
                DoctorCheckStatus::Fail => theme.bold_red(if zh { "[失败]" } else { "[FAIL]" }),
            };
            let label = match (check.id.as_str(), zh) {
                ("config_dir", true) => "配置与数据目录",
                ("config_dir", false) => "Config & Data Dir",
                ("credential_storage", true) => "凭据安全隔离",
                ("credential_storage", false) => "Credential Isolation",
                ("java_detection", true) => "Java 运行时检测",
                ("java_detection", false) => "Java Detection",
                ("client_id", true) => "OAuth Client ID",
                ("client_id", false) => "OAuth Client ID",
                ("default_instance", true) => "默认实例健康度",
                ("default_instance", false) => "Default Instance",
                (other, _) => other,
            };
            println!(
                "  {}  {}  {}",
                badge,
                pad_display_width(label, 22),
                format_doctor_value(check, theme)
            );
        }
        println!("{}", theme.rule(62));
        let summary = if self.healthy {
            if zh {
                theme.bold_green(&format!(
                    "诊断完成：通过 {} 项，警告 {} 项，失败 0 项",
                    self.passed, self.warnings
                ))
            } else {
                theme.bold_green(&format!(
                    "Healthy: {} passed, {} warning(s), 0 failed",
                    self.passed, self.warnings
                ))
            }
        } else if zh {
            theme.bold_red(&format!(
                "发现异常：通过 {} 项，警告 {} 项，失败 {} 项",
                self.passed, self.warnings, self.failures
            ))
        } else {
            theme.bold_red(&format!(
                "Issues found: {} passed, {} warning(s), {} failed",
                self.passed, self.warnings, self.failures
            ))
        };
        println!("  {summary}");
    }
}

fn format_doctor_value(check: &wml_core::tools::DoctorCheck, theme: &Theme) -> String {
    let zh = is_zh();
    let get = |k: &str| check.params.get(k).map(String::as_str).unwrap_or("");
    match check.id.as_str() {
        "credential_storage" => {
            let acc = get("accounts");
            let dir = get("secrets_dir");
            if zh {
                format!("{} (已保存 {} 个账号) {}", check.value, acc, theme.dim(dir))
            } else {
                format!("{} ({} account(s)) {}", check.value, acc, theme.dim(dir))
            }
        }
        "client_id" => match check.value.as_str() {
            "env" => theme.green(tr("configured (WML_MSA_CLIENT_ID env)", "已配置（环境变量 WML_MSA_CLIENT_ID）")),
            "config" => theme.green(tr("configured (config.toml)", "已配置（config.toml）")),
            "embedded" => theme.green(tr("built-in (official release)", "已内置（官方 Release）")),
            _ => theme.yellow(tr("not configured (needed for login)", "未配置（登录前需配置）")),
        },
        "default_instance" => {
            if check.value == "none" {
                theme.yellow(tr("none selected", "尚未设置默认实例"))
            } else if check.status == DoctorCheckStatus::Pass {
                theme.green(&check.value)
            } else {
                theme.red(&format!(
                    "{} ({})",
                    check.value,
                    tr("files missing or incomplete", "文件缺失或不完整")
                ))
            }
        }
        _ => check.value.clone(),
    }
}

// ── Auth DTOs ────────────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct AuthAccountRow {
    pub username: String,
    pub uuid: String,
    pub active: bool,
    pub ownership_verified: bool,
    pub valid: bool,
    pub expires_at: chrono::DateTime<chrono::Utc>,
    pub storage: CredentialBackend,
}

impl AuthAccountRow {
    pub fn from_summary(s: &AccountSummary, selected: Option<&str>) -> Self {
        Self {
            username: s.username.clone(),
            uuid: s.uuid.clone(),
            active: selected == Some(s.username.as_str()),
            ownership_verified: s.ownership_verified,
            valid: s.is_not_expired(),
            expires_at: s.expires_at,
            storage: s.storage,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct AuthListData {
    pub selected: Option<String>,
    pub accounts: Vec<AuthAccountRow>,
}

impl HumanRender for AuthListData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        if self.accounts.is_empty() {
            println!(
                "{}",
                theme.yellow(tr(
                    "No authenticated accounts. Sign in with `wml auth login` (or `wml a li`).",
                    "暂无已登录账号。请运行 `wml auth login`（或简写 `wml a li`）登录正版账号。"
                ))
            );
            return;
        }
        println!(
            "{}",
            theme.bold(&format!(
                "{}  {}  {}  {}  {}",
                pad_display_width(" ", 2),
                pad_display_width(if zh { "用户名" } else { "USERNAME" }, 18),
                pad_display_width("UUID", 34),
                pad_display_width(if zh { "状态" } else { "STATUS" }, 10),
                if zh { "存储方式" } else { "STORAGE" }
            ))
        );
        println!("{}", theme.rule(82));
        for a in &self.accounts {
            let mark = if a.active {
                theme.bold_green("*")
            } else {
                " ".into()
            };
            let st = if a.valid {
                theme.green(if zh { "有效" } else { "valid" })
            } else {
                theme.yellow(if zh { "需刷新" } else { "expired" })
            };
            println!(
                "{}   {}  {}  {}  {}",
                mark,
                theme.bold(&pad_display_width(&a.username, 18)),
                theme.dim(&pad_display_width(&a.uuid, 34)),
                st,
                theme.cyan(&a.storage.to_string())
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct AuthInfoData {
    pub account: AuthAccountRow,
}

impl HumanRender for AuthInfoData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        let a = &self.account;
        println!(
            "{}",
            theme.section(if zh { "正版账号详情" } else { "Account Details" })
        );
        println!(
            "{}",
            theme.kv(
                if zh { "用户名" } else { "Username" },
                14,
                &theme.bold(&a.username)
            )
        );
        println!("{}", theme.kv("UUID", 14, &theme.dim(&a.uuid)));
        let active_val = if a.active {
            theme.green(if zh { "是" } else { "yes" })
        } else {
            theme.dim(if zh { "否" } else { "no" })
        };
        println!(
            "{}",
            theme.kv(if zh { "默认账号" } else { "Active" }, 14, &active_val)
        );
        println!(
            "{}",
            theme.kv(
                if zh { "令牌状态" } else { "Token" },
                14,
                &if a.valid {
                    theme.green(&format!(
                        "{} ({})",
                        if zh { "有效" } else { "valid" },
                        format_local_dt(a.expires_at)
                    ))
                } else {
                    theme.yellow(if zh {
                        "已过期（运行 `wml a up` 刷新）"
                    } else {
                        "expired (run `wml a up` to refresh)"
                    })
                }
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "凭据存储" } else { "Storage" },
                14,
                &theme.cyan(&a.storage.to_string())
            )
        );
    }
}

#[derive(Debug, Serialize)]
pub struct AuthMutationData {
    pub action: String,
    pub username: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uuid: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub storage: Option<CredentialBackend>,
}

impl HumanRender for AuthMutationData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        let msg = match self.action.as_str() {
            "login" => {
                if zh {
                    format!("正版登录并校验所有权成功: {}", self.username)
                } else {
                    format!("Signed in & verified ownership: {}", self.username)
                }
            }
            "logout" => {
                if zh {
                    format!("已退出并清除账号凭据: {}", self.username)
                } else {
                    format!("Signed out and removed credentials: {}", self.username)
                }
            }
            "use" => {
                if zh {
                    format!("已切换当前默认账号为: {}", self.username)
                } else {
                    format!("Switched active account to: {}", self.username)
                }
            }
            "update" => {
                if zh {
                    format!("已刷新令牌并重新校验所有权: {}", self.username)
                } else {
                    format!("Refreshed token & verified ownership: {}", self.username)
                }
            }
            _ => self.username.clone(),
        };
        println!("{} {}", theme.bold_green("✓"), msg);
    }
}

// ── Cfg DTOs ─────────────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct CfgListData {
    pub config_file: PathBuf,
    pub config: Config,
}

impl HumanRender for CfgListData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{}  {}",
            theme.section(if zh { "全局配置 (config.toml)" } else { "Global Configuration (config.toml)" }),
            theme.dim(&self.config_file.display().to_string())
        );
        for &key in Config::valid_keys() {
            let val = self.config.get_key(key).unwrap_or_default();
            let shown = if val.is_empty() {
                theme.dim("(unset)")
            } else if key == "curseforge_api_key" {
                let tail: String = val.chars().rev().take(4).collect::<String>().chars().rev().collect();
                theme.cyan(&format!("***{tail}"))
            } else {
                theme.cyan(&val)
            };
            println!("{}", theme.kv(key, 26, &shown));
        }
    }
}

#[derive(Debug, Serialize)]
pub struct CfgKeyData {
    pub key: String,
    pub value: String,
}

impl HumanRender for CfgKeyData {
    fn render_human(&self, theme: &Theme) {
        let shown = if self.value.is_empty() {
            theme.dim("(unset)")
        } else {
            theme.cyan(&self.value)
        };
        println!("{} = {}", theme.bold(&self.key), shown);
    }
}

#[derive(Debug, Serialize)]
pub struct CfgInitData {
    pub config_file: PathBuf,
    pub language: String,
    pub isolate_versions: bool,
    pub java_selection: String,
    pub java_auto_download: bool,
}

impl HumanRender for CfgInitData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {}",
            theme.bold_green("✓"),
            if zh {
                format!("配置文件已就绪: {}", self.config_file.display())
            } else {
                format!("Configuration initialized: {}", self.config_file.display())
            }
        );
    }
}

#[derive(Debug, Serialize)]
pub struct CfgResetData {
    pub config_file: PathBuf,
    pub reset: bool,
}

impl HumanRender for CfgResetData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {}",
            theme.bold_green("✓"),
            if zh {
                format!("已重置配置文件为默认值: {}", self.config_file.display())
            } else {
                format!("Reset configuration to defaults: {}", self.config_file.display())
            }
        );
    }
}

#[derive(Debug, Serialize)]
pub struct CfgPathsData {
    pub config_dir: PathBuf,
    pub config_file: PathBuf,
    pub data_dir: PathBuf,
    pub state_file: PathBuf,
    pub instances_file: PathBuf,
    pub versions_dir: PathBuf,
    pub libraries_dir: PathBuf,
    pub assets_dir: PathBuf,
    pub runtimes_dir: PathBuf,
    pub cache_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub secrets_dir: PathBuf,
}

impl HumanRender for CfgPathsData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{}",
            theme.section(if zh { "WML 存储与安全隔离路径" } else { "WML Storage & Security Paths" })
        );
        let rows: [(&str, &PathBuf); 12] = [
            ("config_dir", &self.config_dir),
            ("config_file", &self.config_file),
            ("data_dir", &self.data_dir),
            ("state_file", &self.state_file),
            ("instances_file", &self.instances_file),
            ("versions_dir", &self.versions_dir),
            ("libraries_dir", &self.libraries_dir),
            ("assets_dir", &self.assets_dir),
            ("runtimes_dir", &self.runtimes_dir),
            ("cache_dir", &self.cache_dir),
            ("logs_dir", &self.logs_dir),
            ("secrets_dir", &self.secrets_dir),
        ];
        for (k, p) in rows {
            println!("{}", theme.kv(k, 16, &theme.cyan(&p.display().to_string())));
        }
    }
}

// ── Java DTOs ────────────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct JavaListData {
    pub default_selection: String,
    pub auto_download: bool,
    pub runtimes: Vec<DiscoveredJava>,
}

impl HumanRender for JavaListData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{}  {}={}  {}={}",
            theme.section(if zh { "Java 运行时" } else { "Java Runtimes" }),
            theme.dim("java.selection"),
            theme.cyan(&self.default_selection),
            theme.dim("auto_download"),
            theme.cyan(&self.auto_download.to_string())
        );
        if self.runtimes.is_empty() {
            println!(
                "  {}",
                theme.yellow(tr(
                    "No Java runtimes detected. Run `wml java add 21` (or `wml j a 21`) to install an official Mojang runtime.",
                    "未检测到任何 Java 运行时。可运行 `wml java add 21`（或简写 `wml j a 21`）安装官方运行时。"
                ))
            );
            return;
        }
        println!(
            "{}",
            theme.bold(&format!(
                "  {}  {}  {}  {}",
                pad_display_width(if zh { "来源" } else { "SOURCE" }, 10),
                pad_display_width(if zh { "主版本" } else { "MAJOR" }, 8),
                pad_display_width(if zh { "版本" } else { "VERSION" }, 16),
                if zh { "路径" } else { "PATH" }
            ))
        );
        println!("  {}", theme.rule(78));
        for rt in &self.runtimes {
            let src_raw = match (&rt.source, zh) {
                (JavaSource::Managed, true) => "官方托管",
                (JavaSource::Managed, false) => "managed",
                (JavaSource::System, true) => "系统本机",
                (JavaSource::System, false) => "system",
            };
            let src = match rt.source {
                JavaSource::Managed => theme.green(&pad_display_width(src_raw, 10)),
                JavaSource::System => theme.cyan(&pad_display_width(src_raw, 10)),
            };
            println!(
                "  {}  {}  {}  {}",
                src,
                theme.bold(&pad_display_width(&format!("Java {}", rt.major_version), 8)),
                pad_display_width(&rt.raw_version, 16),
                theme.dim(&rt.path.display().to_string())
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct JavaAddData {
    pub record: ManagedRuntimeRecord,
}

impl HumanRender for JavaAddData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {}",
            theme.bold_green("✓"),
            if zh {
                format!(
                    "已安装官方 Java 运行时 '{}' (Java {}): {}",
                    self.record.component,
                    self.record.version_name,
                    self.record.java_executable.display()
                )
            } else {
                format!(
                    "Installed official Java runtime '{}' (Java {}): {}",
                    self.record.component,
                    self.record.version_name,
                    self.record.java_executable.display()
                )
            }
        );
    }
}

#[derive(Debug, Serialize)]
pub struct JavaUseData {
    pub selection: String,
}

impl HumanRender for JavaUseData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {}",
            theme.bold_green("✓"),
            if zh {
                format!("已将全局默认 Java 模板设为: {}", theme.cyan(&self.selection))
            } else {
                format!("Set global default Java template to: {}", theme.cyan(&self.selection))
            }
        );
    }
}

#[derive(Debug, Serialize)]
pub struct JavaRemoveData {
    pub component: String,
    pub removed_path: PathBuf,
}

impl HumanRender for JavaRemoveData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {}",
            theme.bold_green("✓"),
            if zh {
                format!(
                    "已移除托管 Java 运行时 '{}' ({})",
                    self.component,
                    self.removed_path.display()
                )
            } else {
                format!(
                    "Removed managed Java runtime '{}' ({})",
                    self.component,
                    self.removed_path.display()
                )
            }
        );
    }
}

// ── Log DTOs ─────────────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct LogListData {
    pub logs_dir: PathBuf,
    pub entries: Vec<LogEntry>,
}

impl HumanRender for LogListData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        if self.entries.is_empty() {
            println!(
                "{}",
                theme.dim(tr("No log files or crash bundles found.", "暂无日志文件或崩溃诊断包。"))
            );
            return;
        }
        println!(
            "{}",
            theme.bold(&format!(
                "{}  {}  {}  {}",
                pad_display_width(if zh { "类型" } else { "KIND" }, 10),
                pad_display_width(if zh { "大小" } else { "SIZE" }, 10),
                pad_display_width(if zh { "时间" } else { "MODIFIED" }, 18),
                if zh { "文件" } else { "FILE" }
            ))
        );
        println!("{}", theme.rule(78));
        for e in &self.entries {
            let kind = if e.kind == "bundle" {
                theme.yellow(&pad_display_width(&e.kind, 10))
            } else {
                theme.cyan(&pad_display_width(&e.kind, 10))
            };
            println!(
                "{}  {}  {}  {}",
                kind,
                pad_display_width(&format_size_human(e.size_bytes), 10),
                theme.dim(&pad_display_width(&format_local_dt(e.modified_at), 18)),
                e.name
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct LogExportData {
    pub bundle_path: PathBuf,
    pub size_bytes: u64,
}

impl HumanRender for LogExportData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {} ({})",
            theme.bold_green("✓"),
            if zh {
                format!("已导出诊断日志包: {}", self.bundle_path.display())
            } else {
                format!("Exported diagnostic bundle: {}", self.bundle_path.display())
            },
            format_size_human(self.size_bytes)
        );
    }
}

#[derive(Debug, Serialize)]
pub struct LogCleanData {
    pub report: LogCleanReport,
}

impl HumanRender for LogCleanData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {}",
            theme.bold_green("✓"),
            if zh {
                format!(
                    "已清理 {} 个旧日志文件，释放 {}",
                    self.report.deleted_files,
                    format_size_human(self.report.freed_bytes)
                )
            } else {
                format!(
                    "Cleaned {} old log file(s), freed {}",
                    self.report.deleted_files,
                    format_size_human(self.report.freed_bytes)
                )
            }
        );
    }
}

// ── Inst Lifecycle DTOs ──────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
pub struct InstListItem {
    pub id: u32,
    pub name: String,
    pub selected: bool,
    pub minecraft_version: String,
    pub loader: LoaderKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loader_version: Option<String>,
    pub state: InstallState,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct InstListData {
    pub selected: Option<String>,
    pub instances: Vec<InstListItem>,
}

impl HumanRender for InstListData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        if self.instances.is_empty() {
            println!(
                "{}",
                theme.yellow(tr(
                    "No instances installed yet. Run `wml inst add latest --select` (or `wml i a latest --select`).",
                    "暂无已安装实例。运行 `wml inst add latest --select`（或简写 `wml i a latest --select`）快速安装。"
                ))
            );
            return;
        }
        println!(
            "{}",
            theme.bold(&format!(
                "  {}  {}  {}  {}  {}  {}",
                pad_display_width("ID", 4),
                pad_display_width(if zh { "名称" } else { "NAME" }, 22),
                pad_display_width("MC", 10),
                pad_display_width(if zh { "加载器" } else { "LOADER" }, 18),
                pad_display_width(if zh { "状态" } else { "STATE" }, 10),
                if zh { "别名" } else { "ALIASES" }
            ))
        );
        println!("{}", theme.rule(84));
        for item in &self.instances {
            let mark = if item.selected {
                theme.bold_green("*")
            } else {
                " ".into()
            };
            let loader_text = match &item.loader_version {
                Some(v) => format!("{} {v}", item.loader),
                None => item.loader.to_string(),
            };
            let loader_colored = match item.loader {
                LoaderKind::Vanilla => theme.dim(&pad_display_width(&loader_text, 18)),
                _ => theme.magenta(&pad_display_width(&loader_text, 18)),
            };
            let state_colored = match item.state {
                InstallState::Ready => theme.green(&pad_display_width(
                    if zh { "就绪" } else { "ready" },
                    10,
                )),
                InstallState::Installing => theme.yellow(&pad_display_width(
                    if zh { "安装中" } else { "installing" },
                    10,
                )),
                InstallState::Failed => theme.red(&pad_display_width(
                    if zh { "失败" } else { "failed" },
                    10,
                )),
            };
            let aliases = if item.aliases.is_empty() {
                theme.dim("-")
            } else {
                theme.yellow(&item.aliases.join(", "))
            };
            println!(
                "{} {}  {}  {}  {}  {}  {}",
                mark,
                theme.cyan(&pad_display_width(&item.id.to_string(), 4)),
                theme.bold(&pad_display_width(&item.name, 22)),
                pad_display_width(&item.minecraft_version, 10),
                loader_colored,
                state_colored,
                aliases
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct InstInfoData {
    pub instance: Instance,
    pub selected: bool,
    pub instance_dir: PathBuf,
    pub game_dir: PathBuf,
    pub instance_config_path: PathBuf,
    pub effective_java: String,
    pub effective_max_memory_mb: u32,
    pub effective_min_memory_mb: u32,
    pub effective_isolated: bool,
    pub instance_config: InstanceConfig,
    pub content: InstanceContentCounts,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub pending_mods: usize,
}

fn is_zero_usize(v: &usize) -> bool {
    *v == 0
}

impl HumanRender for InstInfoData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        let inst = &self.instance;
        let title = if self.selected {
            format!(
                "{} [ID: {}] {}",
                inst.name,
                inst.id,
                theme.bold_green(if zh { "★ 默认" } else { "★ default" })
            )
        } else {
            format!("{} [ID: {}]", inst.name, inst.id)
        };
        println!("{}", theme.section(&title));
        println!(
            "{}",
            theme.kv(
                if zh { "Minecraft" } else { "Minecraft" },
                16,
                &theme.bold_cyan(&inst.minecraft_version)
            )
        );
        let loader_str = match &inst.loader_version {
            Some(v) => format!("{} ({v})", inst.loader),
            None => inst.loader.to_string(),
        };
        println!(
            "{}",
            theme.kv(
                if zh { "加载器" } else { "Loader" },
                16,
                &theme.magenta(&loader_str)
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "状态" } else { "State" },
                16,
                &match inst.state {
                    InstallState::Ready => theme.green(if zh { "就绪" } else { "ready" }),
                    InstallState::Installing => theme.yellow(if zh { "安装中" } else { "installing" }),
                    InstallState::Failed => theme.red(if zh { "失败" } else { "failed" }),
                }
            )
        );
        if !inst.aliases.is_empty() {
            println!(
                "{}",
                theme.kv(
                    if zh { "别名" } else { "Aliases" },
                    16,
                    &theme.yellow(&inst.aliases.join(", "))
                )
            );
        }
        println!(
            "{}",
            theme.kv(
                if zh { "有效 Java" } else { "Effective Java" },
                16,
                &theme.cyan(&self.effective_java)
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "堆内存" } else { "Heap Memory" },
                16,
                &format!(
                    "{} MiB ~ {} MiB",
                    self.effective_min_memory_mb, self.effective_max_memory_mb
                )
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "版本隔离" } else { "Isolated" },
                16,
                &self.effective_isolated.to_string()
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "游戏目录" } else { "Game Dir" },
                16,
                &theme.dim(&self.game_dir.display().to_string())
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "实例配置" } else { "Instance TOML" },
                16,
                &theme.dim(&self.instance_config_path.display().to_string())
            )
        );
        if !self.instance_config.native_libs.is_empty() {
            let lw = self
                .instance_config
                .native_libs
                .lwjgl
                .map(|m| m.to_string())
                .unwrap_or_else(|| "inherit".into());
            let oa = self
                .instance_config
                .native_libs
                .openal
                .map(|m| m.to_string())
                .unwrap_or_else(|| "inherit".into());
            println!(
                "{}",
                theme.kv(
                    if zh { "原生库" } else { "Native Libs" },
                    16,
                    &format!("LWJGL={lw}, OpenAL={oa}")
                )
            );
        }
        if !self.instance_config.quick_play.is_empty() {
            let qp = &self.instance_config.quick_play;
            let mut parts = Vec::new();
            if let Some(w) = &qp.qp_world {
                parts.push(format!("world={w}"));
            }
            if let Some(s) = &qp.qp_server_address {
                parts.push(format!("server={s}"));
            }
            if let Some(r) = &qp.qp_realms_id {
                parts.push(format!("realms={r}"));
            }
            if let Some(l) = &qp.qp_log_file {
                parts.push(format!("log={l}"));
            }
            println!(
                "{}",
                theme.kv("Quick Play", 16, &theme.cyan(&parts.join(", ")))
            );
        }

        // Content counts summary
        println!();
        println!(
            "{}",
            theme.section(if zh { "实例内容概览" } else { "Instance Content" })
        );
        let c = &self.content;
        println!(
            "{}",
            theme.kv(
                "Mods",
                16,
                &if zh {
                    format!("{} 个 ({} 启用)", c.mods_total, c.mods_enabled)
                } else {
                    format!("{} total ({} enabled)", c.mods_total, c.mods_enabled)
                }
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "世界存档" } else { "Worlds" },
                16,
                &c.worlds.to_string()
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "服务器" } else { "Servers" },
                16,
                &c.servers.to_string()
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "材质包" } else { "Resource Packs" },
                16,
                &c.resource_packs.to_string()
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "光影包" } else { "Shader Packs" },
                16,
                &c.shader_packs.to_string()
            )
        );
        if self.pending_mods > 0 {
            let note = if zh {
                format!("{} 项（运行 `wml i m fx` 补全）", self.pending_mods)
            } else {
                format!("{} item(s) (run `wml i m fx`)", self.pending_mods)
            };
            println!(
                "{}",
                theme.kv(
                    if zh { "待补充 Mod" } else { "Pending Mods" },
                    16,
                    &theme.bold_yellow(&note)
                )
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct InstRunData {
    pub instance: String,
    pub id: u32,
    pub dry_run: bool,
    pub java: PathBuf,
    pub java_major: u32,
    pub working_dir: PathBuf,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stdout_log: Option<PathBuf>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stderr_log: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub command_args: Vec<String>,
}

impl HumanRender for InstRunData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        if self.dry_run {
            println!(
                "{}",
                theme.section(if zh {
                    "模拟启动命令 (--dry-run)"
                } else {
                    "Dry-Run Launch Plan (--dry-run)"
                })
            );
            println!("{}", theme.kv("Instance", 14, &self.instance));
            println!(
                "{}",
                theme.kv("Java", 14, &self.java.display().to_string())
            );
            println!(
                "{}",
                theme.kv("WorkDir", 14, &self.working_dir.display().to_string())
            );
            println!("{}", theme.kv("Args", 14, &self.command_args.len().to_string()));
        } else {
            let code = self.exit_code.unwrap_or(0);
            println!(
                "{} {}",
                theme.bold_green("✓"),
                if zh {
                    format!("实例 '{}' 已正常退出 (退出码 {code})", self.instance)
                } else {
                    format!("Instance '{}' exited cleanly (code {code})", self.instance)
                }
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct InstAddData {
    pub instance: Instance,
    pub selected: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub warnings: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_mods: Vec<ManualCurseForgeMod>,
}

impl HumanRender for InstAddData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {}",
            theme.bold_green("✓"),
            if zh {
                format!(
                    "实例 '{}' [ID: {}] (Minecraft {}, {}) 已安装完成{}",
                    self.instance.name,
                    self.instance.id,
                    self.instance.minecraft_version,
                    self.instance.loader,
                    if self.selected { "并设为默认实例" } else { "" }
                )
            } else {
                format!(
                    "Installed instance '{}' [ID: {}] (Minecraft {}, {}){}",
                    self.instance.name,
                    self.instance.id,
                    self.instance.minecraft_version,
                    self.instance.loader,
                    if self.selected { " (default)" } else { "" }
                )
            }
        );
        for w in &self.warnings {
            println!("  {} {w}", theme.bold_yellow("!"));
        }
        if !self.pending_mods.is_empty() {
            println!(
                "  {} {}",
                theme.bold_yellow("!"),
                if zh {
                    format!(
                        "尚有 {} 个受限 Mod 待补充，随时运行 `wml i m fx -t {}` 引导打开并自动归位。",
                        self.pending_mods.len(),
                        self.instance.name
                    )
                } else {
                    format!(
                        "{} restricted mod(s) still pending; run `wml i m fx -t {}` anytime to complete them.",
                        self.pending_mods.len(),
                        self.instance.name
                    )
                }
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct InstUseData {
    pub instance: String,
    pub id: u32,
}

impl HumanRender for InstUseData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {}",
            theme.bold_green("✓"),
            if zh {
                format!("已将默认实例切换为 '{}' (ID: {})", self.instance, self.id)
            } else {
                format!("Selected default instance '{}' (ID: {})", self.instance, self.id)
            }
        );
    }
}

#[derive(Debug, Serialize)]
pub struct InstSetData {
    pub instance: String,
    pub config_path: PathBuf,
    pub config: InstanceConfig,
}

impl HumanRender for InstSetData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {}",
            theme.bold_green("✓"),
            if zh {
                format!(
                    "已更新实例 '{}' 配置: {}",
                    self.instance,
                    self.config_path.display()
                )
            } else {
                format!(
                    "Updated instance '{}' configuration: {}",
                    self.instance,
                    self.config_path.display()
                )
            }
        );
    }
}

#[derive(Debug, Serialize)]
pub struct InstUpdateData {
    pub check_only: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub check: Option<LoaderUpgradeCheck>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub outcome: Option<LoaderUpgradeOutcome>,
}

impl HumanRender for InstUpdateData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        if let Some(c) = &self.check {
            let cur = c.current_version.as_deref().unwrap_or("unknown");
            if c.up_to_date {
                println!(
                    "{} {}",
                    theme.bold_green("✓"),
                    if zh {
                        format!(
                            "实例 '{}' 的 {} 加载器已是最新版本 ({cur})",
                            c.instance, c.loader
                        )
                    } else {
                        format!(
                            "Instance '{}' {} loader is already up to date ({cur})",
                            c.instance, c.loader
                        )
                    }
                );
            } else {
                println!(
                    "{} {}",
                    theme.bold_cyan("▸"),
                    if zh {
                        format!(
                            "实例 '{}' ({}) 可升级: {} -> {}",
                            c.instance, c.loader, cur, c.target_version
                        )
                    } else {
                        format!(
                            "Update available for '{}' ({}): {} -> {}",
                            c.instance, c.loader, cur, c.target_version
                        )
                    }
                );
            }
            return;
        }
        if let Some(o) = &self.outcome {
            if !o.changed {
                println!(
                    "{} {}",
                    theme.bold_green("✓"),
                    if zh {
                        format!("实例 '{}' 的 {} 已是最新版本 ({})", o.instance, o.loader, o.new_version)
                    } else {
                        format!("Instance '{}' {} is already at {}", o.instance, o.loader, o.new_version)
                    }
                );
            } else {
                let prev = o.previous_version.as_deref().unwrap_or("unknown");
                println!(
                    "{} {}",
                    theme.bold_green("✓"),
                    if zh {
                        format!("已将实例 '{}' 的 {} 升级: {} -> {}", o.instance, o.loader, prev, o.new_version)
                    } else {
                        format!("Upgraded '{}' {}: {} -> {}", o.instance, o.loader, prev, o.new_version)
                    }
                );
            }
        }
    }
}

#[derive(Debug, Serialize)]
pub struct InstRemoveData {
    pub instance: String,
    pub id: u32,
    pub removed_dir: PathBuf,
}

impl HumanRender for InstRemoveData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {}",
            theme.bold_green("✓"),
            if zh {
                format!(
                    "已删除实例 '{}' (ID: {}) 及目录 {}",
                    self.instance,
                    self.id,
                    self.removed_dir.display()
                )
            } else {
                format!(
                    "Removed instance '{}' (ID: {}) and {}",
                    self.instance,
                    self.id,
                    self.removed_dir.display()
                )
            }
        );
    }
}

#[derive(Debug, Serialize)]
pub struct InstAliasRow {
    pub alias: String,
    pub instance: String,
    pub id: u32,
}

#[derive(Debug, Serialize)]
pub struct InstAliasListData {
    pub aliases: Vec<InstAliasRow>,
}

impl HumanRender for InstAliasListData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        if self.aliases.is_empty() {
            println!(
                "{}",
                theme.dim(tr("No instance aliases configured.", "暂未配置任何实例别名。"))
            );
            return;
        }
        println!(
            "{}",
            theme.bold(&format!(
                "{}  {}  {}",
                pad_display_width(if zh { "别名" } else { "ALIAS" }, 18),
                pad_display_width("ID", 6),
                if zh { "目标实例" } else { "INSTANCE" }
            ))
        );
        println!("{}", theme.rule(54));
        for r in &self.aliases {
            println!(
                "{}  {}  {}",
                theme.yellow(&pad_display_width(&r.alias, 18)),
                theme.cyan(&pad_display_width(&r.id.to_string(), 6)),
                theme.bold(&r.instance)
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct InstAliasMutationData {
    pub action: String,
    pub alias: String,
    pub instance: String,
}

impl HumanRender for InstAliasMutationData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        let msg = if self.action == "add" {
            if zh {
                format!("已为实例 '{}' 绑定别名 '{}'", self.instance, self.alias)
            } else {
                format!("Added alias '{}' for instance '{}'", self.alias, self.instance)
            }
        } else if zh {
            format!("已从实例 '{}' 移除别名 '{}'", self.instance, self.alias)
        } else {
            format!("Removed alias '{}' from instance '{}'", self.alias, self.instance)
        };
        println!("{} {msg}", theme.bold_green("✓"));
    }
}

impl HumanRender for MrpackExportReport {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {}",
            theme.bold_green("✓"),
            if zh {
                format!(
                    "已导出 Modrinth 整合包: {} ({})",
                    self.output_path.display(),
                    format_size_human(self.size_bytes)
                )
            } else {
                format!(
                    "Exported Modrinth modpack: {} ({})",
                    self.output_path.display(),
                    format_size_human(self.size_bytes)
                )
            }
        );
        println!(
            "{}",
            theme.kv(
                if zh { "整合包名称" } else { "Pack" },
                14,
                &format!("{} ({})", theme.bold(&self.name), self.pack_version)
            )
        );
        println!(
            "{}",
            theme.kv(
                "Minecraft",
                14,
                &format!(
                    "{} ({}{})",
                    self.minecraft_version,
                    self.loader,
                    self.loader_version
                        .as_deref()
                        .map(|v| format!(" {v}"))
                        .unwrap_or_default()
                )
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "打包统计" } else { "Summary" },
                14,
                &if zh {
                    format!(
                        "索引文件 {} 个 · overrides {} 个 · 已排除 {} 个",
                        self.indexed_files, self.override_files, self.excluded_files
                    )
                } else {
                    format!(
                        "{} indexed · {} override(s) · {} excluded",
                        self.indexed_files, self.override_files, self.excluded_files
                    )
                }
            )
        );
    }
}

// ── Inst Content DTOs (Mod, World, Server, ResourcePack, Shader) ─────────────

#[derive(Debug, Serialize)]
pub struct ModListData {
    pub instance: String,
    pub mods: Vec<InstalledMod>,
    #[serde(default, skip_serializing_if = "is_zero_usize")]
    pub pending_count: usize,
}

impl HumanRender for ModListData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{}  {}",
            theme.section(&format!("{} — Mods", self.instance)),
            theme.dim(&format!("({})", self.mods.len()))
        );
        if self.mods.is_empty() {
            println!(
                "  {}",
                theme.dim(tr("No mods installed in this instance.", "当前实例尚未安装任何 Mod。"))
            );
        } else {
            println!(
                "{}",
                theme.bold(&format!(
                    "  {}  {}  {}  {}  {}",
                    pad_display_width(if zh { "状态" } else { "STATE" }, 8),
                    pad_display_width(if zh { "名称" } else { "NAME" }, 24),
                    pad_display_width(if zh { "版本" } else { "VERSION" }, 14),
                    pad_display_width(if zh { "来源" } else { "SOURCE" }, 10),
                    if zh { "文件名" } else { "FILE" }
                ))
            );
            println!("  {}", theme.rule(86));
            for m in &self.mods {
                let st = if m.enabled {
                    theme.green(&pad_display_width(if zh { "启用" } else { "on" }, 8))
                } else {
                    theme.yellow(&pad_display_width(if zh { "禁用" } else { "off" }, 8))
                };
                let ver = m.version_number.as_deref().unwrap_or("-");
                println!(
                    "  {}  {}  {}  {}  {}",
                    st,
                    theme.bold(&pad_display_width(&m.name, 24)),
                    pad_display_width(ver, 14),
                    theme.cyan(&pad_display_width(&m.source.to_string(), 10)),
                    theme.dim(&m.filename)
                );
            }
        }
        if self.pending_count > 0 {
            println!(
                "\n  {} {}",
                theme.bold_yellow("!"),
                if zh {
                    format!(
                        "尚有 {} 个受限 Mod 待补充，运行 `wml i m fx -t {}` 一键打开并自动归位。",
                        self.pending_count, self.instance
                    )
                } else {
                    format!(
                        "{} restricted mod(s) pending; run `wml i m fx -t {}` to open & auto-import.",
                        self.pending_count, self.instance
                    )
                }
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ModFixData {
    pub instance: String,
    pub report: PendingModsReport,
}

impl HumanRender for ModFixData {
    fn render_human(&self, theme: &Theme) {
        render_pending_mods_table(&self.instance, &self.report, theme);
    }
}

/// Renders a clear, numbered, colorized checklist of pending restricted mods showing exact status,
/// target subfolder (`mods/`, `resourcepacks/`, `shaderpacks/`), and filename.
pub fn render_pending_mods_table(instance: &str, report: &PendingModsReport, theme: &Theme) {
    let zh = is_zh();
    if report.total == 0 {
        println!(
            "{} {}",
            theme.bold_green("✓"),
            if zh {
                format!("实例 '{instance}' 没有待补充的受限 Mod，全部文件已就绪。")
            } else {
                format!("Instance '{instance}' has no pending restricted mods; all files are ready.")
            }
        );
        return;
    }

    let progress_badge = if report.remaining == 0 {
        theme.bold_green(&if zh {
            format!("已全部补齐 ({}/{})", report.satisfied, report.total)
        } else {
            format!("All complete ({}/{})", report.satisfied, report.total)
        })
    } else {
        theme.bold_yellow(&if zh {
            format!(
                "进度: {}/{} 已就绪 · 还缺 {} 项",
                report.satisfied, report.total, report.remaining
            )
        } else {
            format!(
                "Progress: {}/{} ready · {} remaining",
                report.satisfied, report.total, report.remaining
            )
        })
    };

    println!(
        "{}  {}",
        theme.section(&if zh {
            format!("待补充 Mod 清单 — {instance}")
        } else {
            format!("Pending Mods Checklist — {instance}")
        }),
        progress_badge
    );

    if !report.scanned_dirs.is_empty() {
        let dirs_str = report
            .scanned_dirs
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        println!(
            "  {}",
            theme.dim(&if zh {
                format!("自动扫描目录: {dirs_str}  →  自动归位至实例对应目录")
            } else {
                format!("Scanning: {dirs_str}  ->  auto-importing into instance folders")
            })
        );
    }

    println!(
        "\n{}",
        theme.bold(&format!(
            "  {}  {}  {}  {}  {}",
            pad_display_width("#", 4),
            pad_display_width(if zh { "状态" } else { "STATUS" }, 12),
            pad_display_width(if zh { "Mod 名称" } else { "MOD" }, 26),
            pad_display_width(if zh { "归位目录" } else { "FOLDER" }, 15),
            if zh { "文件名" } else { "FILE" }
        ))
    );
    println!("  {}", theme.rule(92));

    for (idx, st) in report.statuses.iter().enumerate() {
        let num = format!("{}", idx + 1);
        let status_cell = if st.installed {
            if st.newly_imported {
                theme.bold_green(&pad_display_width(
                    if zh { "✓ 刚归位" } else { "✓ imported" },
                    12,
                ))
            } else {
                theme.green(&pad_display_width(
                    if zh { "✓ 已就绪" } else { "✓ ready" },
                    12,
                ))
            }
        } else {
            theme.bold_yellow(&pad_display_width(
                if zh { "○ 待下载" } else { "○ missing" },
                12,
            ))
        };
        let name_short = crate::ui::style::clean_and_truncate_display(&st.item.name, 26);
        let folder = format!("{}/", st.item.target_dir);
        let fname = st.item.file_name.as_deref().unwrap_or("(见页面)");
        let fname_short = crate::ui::style::clean_and_truncate_display(fname, 30);

        println!(
            "  {}  {}  {}  {}  {}",
            theme.dim(&pad_display_width(&num, 4)),
            status_cell,
            theme.bold(&pad_display_width(&name_short, 26)),
            theme.cyan(&pad_display_width(&folder, 15)),
            theme.dim(&fname_short)
        );
    }
}

#[derive(Debug, Serialize)]
pub struct ModAddData {
    pub instance: String,
    pub outcome: AddModOutcome,
}

impl HumanRender for ModAddData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        for item in &self.outcome.installed {
            let dep_note = match &item.required_by {
                Some(parent) => theme.dim(&format!(
                    " ({}: {parent})",
                    if zh { "依赖自" } else { "dep of" }
                )),
                None => String::new(),
            };
            println!(
                "{} {} {}{}",
                theme.bold_green("✓"),
                theme.bold(&item.entry.name),
                theme.dim(&item.entry.filename),
                dep_note
            );
        }
        for skipped in &self.outcome.skipped_existing {
            println!(
                "  {} {}",
                theme.dim("·"),
                if zh {
                    format!("已安装，跳过: {skipped}")
                } else {
                    format!("Already installed, skipped: {skipped}")
                }
            );
        }
        for dep_fail in &self.outcome.failed_dependencies {
            println!(
                "  {} {}",
                theme.bold_yellow("!"),
                if zh {
                    format!(
                        "必需依赖 '{}' (由 '{}' 需要) 未安装: {}",
                        dep_fail.dependency, dep_fail.required_by, dep_fail.reason
                    )
                } else {
                    format!(
                        "Required dependency '{}' (needed by '{}') failed: {}",
                        dep_fail.dependency, dep_fail.required_by, dep_fail.reason
                    )
                }
            );
        }
        for fail in &self.outcome.failed_targets {
            println!(
                "  {} {}: {}",
                theme.bold_red("✗"),
                theme.bold(&fail.target),
                fail.reason
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ModUpdateData {
    pub instance: String,
    pub check_only: bool,
    pub statuses: Vec<ModUpdateStatus>,
}

impl HumanRender for ModUpdateData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        if self.statuses.is_empty() {
            println!(
                "{}",
                theme.dim(tr(
                    "No Modrinth-tracked mods found to check.",
                    "未找到可检查更新的 Modrinth Mod。"
                ))
            );
            return;
        }
        let mut any_avail = false;
        for st in &self.statuses {
            if st.updated {
                any_avail = true;
                println!(
                    "{} {} {} -> {}",
                    theme.bold_green("✓"),
                    theme.bold(&st.name),
                    theme.dim(&st.current_version),
                    theme.cyan(&st.latest_version)
                );
            } else if st.update_available {
                any_avail = true;
                println!(
                    "{} {} {} -> {}",
                    theme.bold_yellow("↑"),
                    theme.bold(&st.name),
                    theme.dim(&st.current_version),
                    theme.cyan(&st.latest_version)
                );
            }
        }
        if !any_avail {
            println!(
                "{} {}",
                theme.bold_green("✓"),
                if zh {
                    format!("已检查 {} 个 Mod，全部已是最新。", self.statuses.len())
                } else {
                    format!("Checked {} mod(s); all up to date.", self.statuses.len())
                }
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ModMutationData {
    pub instance: String,
    pub action: String,
    pub mod_entry: InstalledMod,
}

impl HumanRender for ModMutationData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        let verb = match (self.action.as_str(), zh) {
            ("enable", true) => "已启用 Mod",
            ("enable", false) => "Enabled mod",
            ("disable", true) => "已禁用 Mod",
            ("disable", false) => "Disabled mod",
            ("remove", true) => "已删除 Mod",
            ("remove", false) => "Removed mod",
            (other, _) => other,
        };
        println!(
            "{} {verb}: {} ({})",
            theme.bold_green("✓"),
            theme.bold(&self.mod_entry.name),
            theme.dim(&self.mod_entry.filename)
        );
    }
}

#[derive(Debug, Serialize)]
pub struct WorldListData {
    pub instance: String,
    pub worlds: Vec<WorldInfo>,
}

impl HumanRender for WorldListData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{}  {}",
            theme.section(&format!(
                "{} — {}",
                self.instance,
                if zh { "世界存档" } else { "Worlds" }
            )),
            theme.dim(&format!("({})", self.worlds.len()))
        );
        if self.worlds.is_empty() {
            println!(
                "  {}",
                theme.dim(tr("No worlds found in saves/.", "当前实例 saves/ 中暂无世界存档。"))
            );
            return;
        }
        println!(
            "{}",
            theme.bold(&format!(
                "  {}  {}  {}  {}  {}",
                pad_display_width(if zh { "目录" } else { "FOLDER" }, 20),
                pad_display_width(if zh { "世界名" } else { "NAME" }, 22),
                pad_display_width(if zh { "模式" } else { "MODE" }, 12),
                pad_display_width(if zh { "版本" } else { "MC" }, 10),
                if zh { "大小" } else { "SIZE" }
            ))
        );
        println!("  {}", theme.rule(82));
        for w in &self.worlds {
            let mode = match (w.game_mode.as_deref(), w.hardcore) {
                (_, true) => theme.red(&pad_display_width("hardcore", 12)),
                (Some(m), false) => theme.cyan(&pad_display_width(m, 12)),
                (None, false) => theme.dim(&pad_display_width("-", 12)),
            };
            println!(
                "  {}  {}  {}  {}  {}",
                theme.bold(&pad_display_width(&w.folder, 20)),
                pad_display_width(&w.name, 22),
                mode,
                pad_display_width(w.mc_version.as_deref().unwrap_or("-"), 10),
                format_size_human(w.size_bytes)
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct WorldInfoData {
    pub instance: String,
    pub world: WorldInfo,
}

impl HumanRender for WorldInfoData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        let w = &self.world;
        println!(
            "{}",
            theme.section(&format!("{} / {}", self.instance, w.name))
        );
        println!(
            "{}",
            theme.kv(if zh { "目录名" } else { "Folder" }, 14, &w.folder)
        );
        println!(
            "{}",
            theme.kv(
                if zh { "游戏模式" } else { "Game Mode" },
                14,
                &if w.hardcore {
                    theme.red("hardcore")
                } else {
                    theme.cyan(w.game_mode.as_deref().unwrap_or("-"))
                }
            )
        );
        println!(
            "{}",
            theme.kv(
                "Minecraft",
                14,
                w.mc_version.as_deref().unwrap_or("-")
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "最后游玩" } else { "Last Played" },
                14,
                &w.last_played_ms
                    .map(format_epoch_ms)
                    .unwrap_or_else(|| "-".into())
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "文件数" } else { "Files" },
                14,
                &w.file_count.to_string()
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "占用空间" } else { "Size" },
                14,
                &format_size_human(w.size_bytes)
            )
        );
        println!(
            "{}",
            theme.kv(
                if zh { "路径" } else { "Path" },
                14,
                &theme.dim(&w.path.display().to_string())
            )
        );
    }
}

#[derive(Debug, Serialize)]
pub struct WorldExportData {
    pub instance: String,
    pub world: WorldInfo,
    pub archive_path: PathBuf,
    pub archive_size_bytes: u64,
}

impl HumanRender for WorldExportData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {} ({})",
            theme.bold_green("✓"),
            if zh {
                format!(
                    "已导出世界 '{}' 至 {}",
                    self.world.folder,
                    self.archive_path.display()
                )
            } else {
                format!(
                    "Exported world '{}' to {}",
                    self.world.folder,
                    self.archive_path.display()
                )
            },
            format_size_human(self.archive_size_bytes)
        );
    }
}

#[derive(Debug, Serialize)]
pub struct WorldRemoveData {
    pub instance: String,
    pub world: WorldInfo,
}

impl HumanRender for WorldRemoveData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{} {}",
            theme.bold_green("✓"),
            if zh {
                format!("已删除世界存档 '{}' ({})", self.world.folder, self.world.name)
            } else {
                format!("Removed world '{}' ({})", self.world.folder, self.world.name)
            }
        );
    }
}

#[derive(Debug, Serialize)]
pub struct ServerListData {
    pub instance: String,
    pub servers: Vec<ServerEntry>,
}

impl HumanRender for ServerListData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        println!(
            "{}  {}",
            theme.section(&format!(
                "{} — {}",
                self.instance,
                if zh { "服务器列表" } else { "Servers" }
            )),
            theme.dim(&format!("({})", self.servers.len()))
        );
        if self.servers.is_empty() {
            println!(
                "  {}",
                theme.dim(tr("No servers in servers.dat.", "当前实例 servers.dat 中暂无服务器。"))
            );
            return;
        }
        println!(
            "{}",
            theme.bold(&format!(
                "  {}  {}  {}  {}",
                pad_display_width("#", 4),
                pad_display_width(if zh { "名称" } else { "NAME" }, 22),
                pad_display_width(if zh { "地址" } else { "ADDRESS" }, 28),
                if zh { "材质策略" } else { "TEXTURES" }
            ))
        );
        println!("  {}", theme.rule(74));
        for s in &self.servers {
            let tex = match s.accept_textures {
                Some(true) => theme.green(if zh { "启用" } else { "enabled" }),
                Some(false) => theme.yellow(if zh { "禁用" } else { "disabled" }),
                None => theme.dim(if zh { "询问" } else { "prompt" }),
            };
            println!(
                "  {}  {}  {}  {}",
                theme.cyan(&pad_display_width(&s.index.to_string(), 4)),
                theme.bold(&pad_display_width(&s.name, 22)),
                pad_display_width(&s.ip, 28),
                tex
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct ServerMutationData {
    pub instance: String,
    pub action: String,
    pub server: ServerEntry,
}

impl HumanRender for ServerMutationData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        let verb = if self.action == "add" {
            if zh { "已添加服务器" } else { "Added server" }
        } else if zh {
            "已移除服务器"
        } else {
            "Removed server"
        };
        println!(
            "{} {verb}: {} ({})",
            theme.bold_green("✓"),
            theme.bold(&self.server.name),
            theme.cyan(&self.server.ip)
        );
    }
}

#[derive(Debug, Serialize)]
pub struct PackListData {
    pub instance: String,
    pub kind: ContentPackKind,
    pub packs: Vec<ContentPackEntry>,
}

impl HumanRender for PackListData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        let label = match (self.kind, zh) {
            (ContentPackKind::ResourcePack, true) => "材质包",
            (ContentPackKind::ResourcePack, false) => "Resource Packs",
            (ContentPackKind::ShaderPack, true) => "光影包",
            (ContentPackKind::ShaderPack, false) => "Shader Packs",
        };
        println!(
            "{}  {}",
            theme.section(&format!("{} — {label}", self.instance)),
            theme.dim(&format!("({})", self.packs.len()))
        );
        if self.packs.is_empty() {
            let empty_msg = if zh {
                format!("当前实例暂无已安装的{label}。")
            } else {
                format!("No {} installed in this instance.", label.to_ascii_lowercase())
            };
            println!("  {}", theme.dim(&empty_msg));
            return;
        }
        println!(
            "{}",
            theme.bold(&format!(
                "  {}  {}  {}  {}  {}",
                pad_display_width(if zh { "状态" } else { "STATE" }, 8),
                pad_display_width(if zh { "名称" } else { "NAME" }, 24),
                pad_display_width(if zh { "来源" } else { "SOURCE" }, 10),
                pad_display_width(if zh { "大小" } else { "SIZE" }, 10),
                if zh { "文件" } else { "FILE" }
            ))
        );
        println!("  {}", theme.rule(82));
        for p in &self.packs {
            let st = if p.enabled {
                theme.green(&pad_display_width(if zh { "启用" } else { "on" }, 8))
            } else {
                theme.yellow(&pad_display_width(if zh { "禁用" } else { "off" }, 8))
            };
            println!(
                "  {}  {}  {}  {}  {}",
                st,
                theme.bold(&pad_display_width(&p.name, 24)),
                theme.cyan(&pad_display_width(&p.source.to_string(), 10)),
                pad_display_width(&format_size_human(p.size_bytes), 10),
                theme.dim(&p.filename)
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct PackAddData {
    pub instance: String,
    pub kind: ContentPackKind,
    pub outcome: AddContentPacksOutcome,
}

impl HumanRender for PackAddData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        for p in &self.outcome.installed {
            println!(
                "{} {} ({})",
                theme.bold_green("✓"),
                theme.bold(&p.name),
                theme.dim(&p.filename)
            );
        }
        for s in &self.outcome.skipped_existing {
            println!(
                "  {} {}",
                theme.dim("·"),
                if zh {
                    format!("已安装，跳过: {s}")
                } else {
                    format!("Already installed, skipped: {s}")
                }
            );
        }
        for f in &self.outcome.failed {
            println!(
                "  {} {}: {}",
                theme.bold_red("✗"),
                theme.bold(&f.target),
                f.reason
            );
        }
    }
}

#[derive(Debug, Serialize)]
pub struct PackMutationData {
    pub instance: String,
    pub action: String,
    pub pack: ContentPackEntry,
}

impl HumanRender for PackMutationData {
    fn render_human(&self, theme: &Theme) {
        let zh = is_zh();
        let verb = match (self.action.as_str(), zh) {
            ("enable", true) => "已启用",
            ("enable", false) => "Enabled",
            ("disable", true) => "已禁用",
            ("disable", false) => "Disabled",
            ("remove", true) => "已删除",
            ("remove", false) => "Removed",
            (other, _) => other,
        };
        println!(
            "{} {verb}: {} ({})",
            theme.bold_green("✓"),
            theme.bold(&self.pack.name),
            theme.dim(&self.pack.filename)
        );
    }
}

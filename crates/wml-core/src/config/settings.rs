use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;

use serde::{Deserialize, Serialize};
use toml_edit::{Array, DocumentMut, Item, Table, Value};

use crate::config::atomic::atomic_write_str;
use crate::error::{Result, WmlError};
use crate::launch::{NativeLibMode, NativeLibsConfig};

pub const CONFIG_SCHEMA_VERSION: u32 = 1;

/// User-facing language preference persisted in `config.toml` (`auto`, `zh`, or `en`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LanguageSetting {
    #[default]
    Auto,
    Zh,
    En,
}

impl fmt::Display for LanguageSetting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => write!(f, "auto"),
            Self::Zh => write!(f, "zh"),
            Self::En => write!(f, "en"),
        }
    }
}

impl FromStr for LanguageSetting {
    type Err = WmlError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "auto" => Ok(Self::Auto),
            "zh" | "zh-cn" | "zh_cn" | "cn" | "chinese" => Ok(Self::Zh),
            "en" | "en-us" | "en_us" | "english" => Ok(Self::En),
            other => Err(WmlError::Config(format!(
                "Invalid language '{other}': expected 'auto', 'zh', or 'en'"
            ))),
        }
    }
}

/// Locale used solely when generating commented `config.toml` / `instance.toml` templates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CommentLocale {
    #[default]
    En,
    Zh,
}

fn default_schema_version() -> u32 {
    CONFIG_SCHEMA_VERSION
}

fn default_java_selection() -> String {
    "auto".to_string()
}

fn default_false() -> bool {
    false
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum DownloadSource {
    #[default]
    Official,
}

impl fmt::Display for DownloadSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Official => write!(f, "official"),
        }
    }
}

impl FromStr for DownloadSource {
    type Err = WmlError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "official" | "mojang" => Ok(Self::Official),
            other => Err(WmlError::Config(format!(
                "Unknown download_source '{other}'; only 'official' is supported"
            ))),
        }
    }
}

fn deserialize_download_source<'de, D>(
    deserializer: D,
) -> std::result::Result<DownloadSource, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let _ = toml::Value::deserialize(deserializer)?;
    Ok(DownloadSource::Official)
}

/// Global Java management defaults and template copied into newly created instance configs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct JavaConfig {
    /// `"auto"` (system default + auto-match version requirement), a major version (`"8"`, `"17"`, `"21"`),
    /// or an explicit path to a `java` executable.
    #[serde(default = "default_java_selection")]
    pub selection: String,
    /// Whether WML automatically downloads the official Mojang Java runtime without prompting
    /// when no compatible Java runtime is found locally or in managed runtimes (default: `false`).
    #[serde(default = "default_false")]
    pub auto_download: bool,
}

impl Default for JavaConfig {
    fn default() -> Self {
        Self {
            selection: default_java_selection(),
            auto_download: false,
        }
    }
}

/// User-editable persistent preferences stored in `config_dir/config.toml`.
///
/// High-frequency state (`selected_instance`, `selected_account`) lives in `data_dir/state.json`,
/// and sensitive tokens live exclusively in OS Keyring or encrypted `secrets_dir/credentials.enc`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    /// Interface language (`auto`, `zh`, or `en`).
    pub language: LanguageSetting,
    /// Optional persistent override for game data storage directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data_dir: Option<PathBuf>,
    /// Download source (strictly `official`).
    #[serde(default, deserialize_with = "deserialize_download_source")]
    pub download_source: DownloadSource,
    /// Maximum JVM heap memory in MiB.
    pub max_memory_mb: u32,
    /// Minimum JVM heap memory in MiB.
    pub min_memory_mb: u32,
    /// Extra JVM arguments appended at launch.
    pub extra_jvm_args: Vec<String>,
    /// Whether instances isolate game files into `versions/<name>/` by default.
    pub isolate_versions: bool,
    /// Whether to stream live game stdout/stderr to the terminal by default.
    pub show_game_log: bool,
    /// Maximum concurrent downloads (default: 12, range: 1..=64).
    pub max_concurrent_downloads: usize,
    /// HTTP connection timeout in seconds (default: 15).
    pub connect_timeout_secs: u64,
    /// Streaming read idle timeout in seconds (default: 30; resets on each received chunk).
    pub read_timeout_secs: u64,
    /// Maximum per-file download retry attempts (default: 3, range: 1..=10).
    pub download_retries: u32,
    /// Maximum visible active worker rows in the multi-line progress panel (default: 5, range: 1..=10).
    pub progress_slots: usize,
    /// Optional game window width.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_width: Option<u32>,
    /// Optional game window height.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_height: Option<u32>,
    /// Fullscreen flag.
    pub fullscreen: bool,
    /// Optional custom Azure Application (Client) ID override (official builds embed one automatically).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub msa_client_id: Option<String>,
    /// Optional custom CurseForge Core API v1 key override (official builds embed one automatically).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub curseforge_api_key: Option<String>,
    /// Default Java configuration template for all instances.
    #[serde(default)]
    pub java: JavaConfig,
    /// Optional global defaults for system/custom LWJGL and OpenAL native libraries.
    #[serde(default)]
    pub native_libs: NativeLibsConfig,
    /// Legacy alias for `java.selection` when manually placed at top-level in TOML.
    #[serde(default, skip_serializing)]
    pub java_path: Option<PathBuf>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            schema_version: CONFIG_SCHEMA_VERSION,
            language: LanguageSetting::Auto,
            data_dir: None,
            download_source: DownloadSource::Official,
            max_memory_mb: 2048,
            min_memory_mb: 512,
            extra_jvm_args: Vec::new(),
            isolate_versions: true,
            show_game_log: false,
            max_concurrent_downloads: 12,
            connect_timeout_secs: 15,
            read_timeout_secs: 30,
            download_retries: 3,
            progress_slots: 5,
            window_width: None,
            window_height: None,
            fullscreen: false,
            msa_client_id: None,
            curseforge_api_key: None,
            java: JavaConfig::default(),
            native_libs: NativeLibsConfig::default(),
            java_path: None,
        }
    }
}

impl Config {
    /// Loads `config.toml` if it exists, or returns built-in defaults.
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = fs::read_to_string(path).map_err(|e| WmlError::io_path(path, e))?;
        let mut cfg: Self = toml::from_str(&content).map_err(|e| {
            WmlError::Config(format!("Failed to parse TOML config '{}': {e}", path.display()))
        })?;
        cfg.normalize();
        Ok(cfg)
    }

    pub fn normalize(&mut self) {
        if self.schema_version == 0 {
            self.schema_version = CONFIG_SCHEMA_VERSION;
        }
        if self.max_concurrent_downloads == 0 {
            self.max_concurrent_downloads = 12;
        } else {
            self.max_concurrent_downloads = self.max_concurrent_downloads.clamp(1, 64);
        }
        if self.connect_timeout_secs == 0 {
            self.connect_timeout_secs = 15;
        } else {
            self.connect_timeout_secs = self.connect_timeout_secs.clamp(1, 300);
        }
        if self.read_timeout_secs == 0 {
            self.read_timeout_secs = 30;
        } else {
            self.read_timeout_secs = self.read_timeout_secs.clamp(1, 600);
        }
        if self.download_retries == 0 {
            self.download_retries = 3;
        } else {
            self.download_retries = self.download_retries.clamp(1, 10);
        }
        if self.progress_slots == 0 {
            self.progress_slots = 5;
        } else {
            self.progress_slots = self.progress_slots.clamp(1, 10);
        }
        if self.java.selection.trim().is_empty() {
            self.java.selection = "auto".to_string();
        }
        if self.java.selection.eq_ignore_ascii_case("auto") {
            if let Some(legacy_path) = self.java_path.take() {
                let s = legacy_path.display().to_string();
                if !s.trim().is_empty() {
                    self.java.selection = s;
                }
            }
        } else {
            self.java_path = None;
        }
    }

    /// Renders a well-commented `config.toml` template in the requested locale.
    pub fn render_commented_toml(&self, lang: CommentLocale) -> String {
        let mut cfg = self.clone();
        cfg.normalize();

        let data_dir_line = match &cfg.data_dir {
            Some(p) => format!("data_dir = {}", toml_quote(&p.display().to_string())),
            None => match lang {
                CommentLocale::Zh => "# data_dir = \"\"  # 可选：自定义游戏数据存储根目录".into(),
                CommentLocale::En => "# data_dir = \"\"  # Optional: custom game data storage directory".into(),
            },
        };
        let window_w_line = match cfg.window_width {
            Some(w) => format!("window_width = {w}"),
            None => "# window_width = 1280".into(),
        };
        let window_h_line = match cfg.window_height {
            Some(h) => format!("window_height = {h}"),
            None => "# window_height = 720".into(),
        };
        let client_id_line = match &cfg.msa_client_id {
            Some(id) if !id.trim().is_empty() => format!("msa_client_id = {}", toml_quote(id)),
            _ => match lang {
                CommentLocale::Zh => "# msa_client_id = \"\"  # 官方发行版已内置 Client ID，通常无需填写".into(),
                CommentLocale::En => "# msa_client_id = \"\"  # Built into official releases; override only if needed".into(),
            },
        };
        let cf_key_line = match &cfg.curseforge_api_key {
            Some(k) if !k.trim().is_empty() => format!("curseforge_api_key = {}", toml_quote(k)),
            _ => match lang {
                CommentLocale::Zh => "# curseforge_api_key = \"\"  # 官方发行版已内置 CurseForge API Key，通常无需填写".into(),
                CommentLocale::En => "# curseforge_api_key = \"\"  # Built into official releases; override only if needed".into(),
            },
        };
        let extra_args_toml = {
            let quoted: Vec<String> = cfg.extra_jvm_args.iter().map(|a| toml_quote(a)).collect();
            format!("[{}]", quoted.join(", "))
        };

        match lang {
            CommentLocale::Zh => format!(
                r#"# WML 主配置文件 (config.toml)
# 可直接编辑本文件；使用 `wml cfg set` 修改时会自动保留你的注释与排版。
schema_version = {schema_version}

# 界面语言: "auto"（跟随系统）| "zh"（简体中文）| "en"（English）
language = {language}

# 游戏数据存储目录（Windows 默认当前目录 .\.wml，Linux 遵循 XDG 目录规范）
{data_dir_line}

# 下载源（严格遵循 Mojang EULA，仅支持官方源 "official"）
download_source = "official"

# 默认 JVM 内存分配（单位：MiB）
max_memory_mb = {max_mem}
min_memory_mb = {min_mem}

# 启动时附加的额外 JVM 参数列表
extra_jvm_args = {extra_args}

# 默认开启版本隔离（每个实例独立保存在 versions/<实例名>/ 目录中）
isolate_versions = {isolate}

# 启动游戏时是否在终端实时输出游戏日志（可用 --with-log / --no-log 临时覆盖）
show_game_log = {show_log}

# 并发下载最大连接数（1..=64，默认 12）
max_concurrent_downloads = {concurrency}

# 连接超时秒数（默认 15）与流式读取空闲超时秒数（默认 30，持续有字节到达不会超时）
connect_timeout_secs = {connect_timeout}
read_timeout_secs = {read_timeout}

# 单文件下载最大重试次数（1..=10，默认 3）与多行进度槽位上限（1..=10，默认 5）
download_retries = {retries}
progress_slots = {progress_slots}

# 游戏窗口尺寸与全屏设置
{window_w_line}
{window_h_line}
fullscreen = {fullscreen}

# Microsoft OAuth2 Client ID 覆盖项
{client_id_line}

# CurseForge Core API v1 Key 覆盖项（用于 CurseForge 整合包自动下载）
{cf_key_line}

# 默认 Java 配置模板（新建实例时会自动复制为实例级 instance.toml 模板）
[java]
# Java 选择策略：
#   "auto"          - 自动匹配游戏所需版本，优先使用 WML 托管官方运行时或系统默认 Java
#   "8" / "17" / "21" - 指定主版本号
#   "/path/to/java" - 指定具体 Java 可执行文件路径
selection = {java_sel}
# 当本机与托管目录缺少所需主版本时，是否免询问自动从 Mojang 官方源下载对应 Java 运行时（默认 false，缺省时仅询问用户）
auto_download = {java_auto_dl}
"#,
                schema_version = CONFIG_SCHEMA_VERSION,
                language = toml_quote(&cfg.language.to_string()),
                max_mem = cfg.max_memory_mb,
                min_mem = cfg.min_memory_mb,
                extra_args = extra_args_toml,
                isolate = cfg.isolate_versions,
                show_log = cfg.show_game_log,
                concurrency = cfg.max_concurrent_downloads,
                connect_timeout = cfg.connect_timeout_secs,
                read_timeout = cfg.read_timeout_secs,
                retries = cfg.download_retries,
                progress_slots = cfg.progress_slots,
                fullscreen = cfg.fullscreen,
                java_sel = toml_quote(&cfg.java.selection),
                java_auto_dl = cfg.java.auto_download,
            ),
            CommentLocale::En => format!(
                r#"# WML Primary Configuration (config.toml)
# Feel free to edit this file directly; `wml cfg set` preserves your comments and formatting.
schema_version = {schema_version}

# Interface language: "auto" (system locale) | "zh" (Simplified Chinese) | "en" (English)
language = {language}

# Game data storage directory (Windows default: .\.wml; Linux: XDG standard directories)
{data_dir_line}

# Download source (strictly official endpoints only for Mojang EULA compliance)
download_source = "official"

# Default JVM heap memory allocation (in MiB)
max_memory_mb = {max_mem}
min_memory_mb = {min_mem}

# Extra JVM arguments appended when launching
extra_jvm_args = {extra_args}

# Isolate each instance's game files inside versions/<name>/ by default
isolate_versions = {isolate}

# Stream live game stdout/stderr to the terminal by default (override with --with-log / --no-log)
show_game_log = {show_log}

# Maximum concurrent downloads (1..=64, default: 12)
max_concurrent_downloads = {concurrency}

# Connection timeout (default: 15s) and streaming idle read timeout (default: 30s; resets per chunk)
connect_timeout_secs = {connect_timeout}
read_timeout_secs = {read_timeout}

# Max per-file retry attempts (1..=10, default: 3) and active progress panel rows (1..=10, default: 5)
download_retries = {retries}
progress_slots = {progress_slots}

# Game window dimensions and fullscreen preference
{window_w_line}
{window_h_line}
fullscreen = {fullscreen}

# Optional Microsoft OAuth2 Client ID override
{client_id_line}

# Optional CurseForge Core API v1 key override (for CurseForge modpack downloads)
{cf_key_line}

# Default Java template (automatically copied into each newly created instance's instance.toml)
[java]
# Java selection strategy:
#   "auto"          - Auto-match version requirement using managed runtimes or system default Java
#   "8" / "17" / "21" - Pin to a specific major Java version
#   "/path/to/java" - Explicit path to a Java executable
selection = {java_sel}
# Automatically download official Mojang Java without prompting when missing (default: false; prompts interactively)
auto_download = {java_auto_dl}
"#,
                schema_version = CONFIG_SCHEMA_VERSION,
                language = toml_quote(&cfg.language.to_string()),
                max_mem = cfg.max_memory_mb,
                min_mem = cfg.min_memory_mb,
                extra_args = extra_args_toml,
                isolate = cfg.isolate_versions,
                show_log = cfg.show_game_log,
                concurrency = cfg.max_concurrent_downloads,
                connect_timeout = cfg.connect_timeout_secs,
                read_timeout = cfg.read_timeout_secs,
                retries = cfg.download_retries,
                progress_slots = cfg.progress_slots,
                fullscreen = cfg.fullscreen,
                java_sel = toml_quote(&cfg.java.selection),
                java_auto_dl = cfg.java.auto_download,
            ),
        }
    }

    /// Writes a fresh commented `config.toml` atomically in the given locale.
    pub fn save_with_comments(&self, path: &Path, lang: CommentLocale) -> Result<()> {
        let rendered = self.render_commented_toml(lang);
        atomic_write_str(path, &rendered)
    }

    /// Updates a single key in `config.toml` using `toml_edit`, preserving all user comments and layout.
    pub fn update_key_in_file(
        path: &Path,
        key: &str,
        value: &str,
        lang: CommentLocale,
    ) -> Result<Self> {
        let mut cfg = Self::load(path)?;
        cfg.set_key(key, value)?;

        let existing_text = if path.exists() {
            fs::read_to_string(path).map_err(|e| WmlError::io_path(path, e))?
        } else {
            Self::default().render_commented_toml(lang)
        };

        let mut doc: DocumentMut = existing_text.parse().map_err(|e| {
            WmlError::Config(format!("Failed to parse TOML document '{}': {e}", path.display()))
        })?;

        if doc.get("schema_version").is_none() {
            doc["schema_version"] = toml_edit::value(CONFIG_SCHEMA_VERSION as i64);
        }

        apply_key_to_toml_doc(&mut doc, key, &cfg);
        atomic_write_str(path, &doc.to_string())?;
        Ok(cfg)
    }

    pub fn get_key(&self, key: &str) -> Result<String> {
        match key {
            "language" => Ok(self.language.to_string()),
            "data_dir" => Ok(self
                .data_dir
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default()),
            "download_source" => Ok(self.download_source.to_string()),
            "java" | "java.selection" | "java_path" => Ok(self.java.selection.clone()),
            "java.auto_download" | "java_auto_download" => Ok(self.java.auto_download.to_string()),
            "max_memory_mb" => Ok(self.max_memory_mb.to_string()),
            "min_memory_mb" => Ok(self.min_memory_mb.to_string()),
            "extra_jvm_args" => Ok(self.extra_jvm_args.join(" ")),
            "isolate_versions" => Ok(self.isolate_versions.to_string()),
            "show_game_log" => Ok(self.show_game_log.to_string()),
            "max_concurrent_downloads" => Ok(self.max_concurrent_downloads.to_string()),
            "connect_timeout_secs" => Ok(self.connect_timeout_secs.to_string()),
            "read_timeout_secs" => Ok(self.read_timeout_secs.to_string()),
            "download_retries" => Ok(self.download_retries.to_string()),
            "progress_slots" => Ok(self.progress_slots.to_string()),
            "window_width" => Ok(self
                .window_width
                .map(|v| v.to_string())
                .unwrap_or_default()),
            "window_height" => Ok(self
                .window_height
                .map(|v| v.to_string())
                .unwrap_or_default()),
            "fullscreen" => Ok(self.fullscreen.to_string()),
            "msa_client_id" => Ok(self.msa_client_id.clone().unwrap_or_default()),
            "curseforge_api_key" => Ok(self.curseforge_api_key.clone().unwrap_or_default()),
            "native_libs.lwjgl" => Ok(self.native_libs.lwjgl.to_string()),
            "native_libs.lwjgl_path" => Ok(self
                .native_libs
                .lwjgl_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default()),
            "native_libs.openal" => Ok(self.native_libs.openal.to_string()),
            "native_libs.openal_path" => Ok(self
                .native_libs
                .openal_path
                .as_ref()
                .map(|p| p.display().to_string())
                .unwrap_or_default()),
            other => Err(WmlError::Config(format!(
                "Unknown config key '{other}'. Valid keys: {}",
                Self::valid_keys().join(", ")
            ))),
        }
    }

    pub fn set_key(&mut self, key: &str, value: &str) -> Result<()> {
        let trimmed = value.trim();
        match key {
            "language" => {
                self.language = <LanguageSetting as FromStr>::from_str(trimmed)?;
            }
            "data_dir" => {
                self.data_dir = if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
                    None
                } else {
                    Some(PathBuf::from(trimmed))
                };
            }
            "download_source" => {
                self.download_source = <DownloadSource as FromStr>::from_str(trimmed)?;
            }
            "java" | "java.selection" | "java_path" => {
                self.java.selection = if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto")
                {
                    "auto".to_string()
                } else {
                    trimmed.to_string()
                };
                self.java_path = None;
            }
            "java.auto_download" | "java_auto_download" => {
                self.java.auto_download = parse_bool(key, trimmed)?;
            }
            "max_memory_mb" => {
                let v: u32 = trimmed.parse().map_err(|_| {
                    WmlError::Config(format!("max_memory_mb must be an integer, got '{trimmed}'"))
                })?;
                if v < 256 {
                    return Err(WmlError::Config("max_memory_mb must be at least 256".into()));
                }
                self.max_memory_mb = v;
            }
            "min_memory_mb" => {
                let v: u32 = trimmed.parse().map_err(|_| {
                    WmlError::Config(format!("min_memory_mb must be an integer, got '{trimmed}'"))
                })?;
                if v < 64 {
                    return Err(WmlError::Config("min_memory_mb must be at least 64".into()));
                }
                self.min_memory_mb = v;
            }
            "extra_jvm_args" => {
                self.extra_jvm_args = trimmed
                    .split_whitespace()
                    .map(str::to_string)
                    .collect();
            }
            "isolate_versions" => {
                self.isolate_versions = parse_bool(key, trimmed)?;
            }
            "show_game_log" => {
                self.show_game_log = parse_bool(key, trimmed)?;
            }
            "max_concurrent_downloads" => {
                let v: usize = trimmed.parse().map_err(|_| {
                    WmlError::Config(format!(
                        "max_concurrent_downloads must be an integer, got '{trimmed}'"
                    ))
                })?;
                if !(1..=64).contains(&v) {
                    return Err(WmlError::Config(
                        "max_concurrent_downloads must be between 1 and 64".into(),
                    ));
                }
                self.max_concurrent_downloads = v;
            }
            "connect_timeout_secs" => {
                let v: u64 = trimmed.parse().map_err(|_| {
                    WmlError::Config(format!(
                        "connect_timeout_secs must be an integer, got '{trimmed}'"
                    ))
                })?;
                if !(1..=300).contains(&v) {
                    return Err(WmlError::Config(
                        "connect_timeout_secs must be between 1 and 300".into(),
                    ));
                }
                self.connect_timeout_secs = v;
            }
            "read_timeout_secs" => {
                let v: u64 = trimmed.parse().map_err(|_| {
                    WmlError::Config(format!(
                        "read_timeout_secs must be an integer, got '{trimmed}'"
                    ))
                })?;
                if !(1..=600).contains(&v) {
                    return Err(WmlError::Config(
                        "read_timeout_secs must be between 1 and 600".into(),
                    ));
                }
                self.read_timeout_secs = v;
            }
            "download_retries" => {
                let v: u32 = trimmed.parse().map_err(|_| {
                    WmlError::Config(format!(
                        "download_retries must be an integer, got '{trimmed}'"
                    ))
                })?;
                if !(1..=10).contains(&v) {
                    return Err(WmlError::Config(
                        "download_retries must be between 1 and 10".into(),
                    ));
                }
                self.download_retries = v;
            }
            "progress_slots" => {
                let v: usize = trimmed.parse().map_err(|_| {
                    WmlError::Config(format!(
                        "progress_slots must be an integer, got '{trimmed}'"
                    ))
                })?;
                if !(1..=10).contains(&v) {
                    return Err(WmlError::Config(
                        "progress_slots must be between 1 and 10".into(),
                    ));
                }
                self.progress_slots = v;
            }
            "window_width" => {
                self.window_width = parse_opt_u32(key, trimmed)?;
            }
            "window_height" => {
                self.window_height = parse_opt_u32(key, trimmed)?;
            }
            "fullscreen" => {
                self.fullscreen = parse_bool(key, trimmed)?;
            }
            "msa_client_id" => {
                self.msa_client_id = if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none")
                {
                    None
                } else {
                    Some(trimmed.to_string())
                };
            }
            "curseforge_api_key" => {
                self.curseforge_api_key =
                    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
                        None
                    } else {
                        Some(trimmed.to_string())
                    };
            }
            "native_libs.lwjgl" => {
                self.native_libs.lwjgl = <NativeLibMode as FromStr>::from_str(trimmed)?;
            }
            "native_libs.lwjgl_path" => {
                self.native_libs.lwjgl_path =
                    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
                        None
                    } else {
                        Some(PathBuf::from(trimmed))
                    };
            }
            "native_libs.openal" => {
                self.native_libs.openal = <NativeLibMode as FromStr>::from_str(trimmed)?;
            }
            "native_libs.openal_path" => {
                self.native_libs.openal_path =
                    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("none") {
                        None
                    } else {
                        Some(PathBuf::from(trimmed))
                    };
            }
            other => {
                return Err(WmlError::Config(format!(
                    "Unknown config key '{other}'. Valid keys: {}",
                    Self::valid_keys().join(", ")
                )));
            }
        }
        Ok(())
    }

    pub fn valid_keys() -> &'static [&'static str] {
        &[
            "language",
            "data_dir",
            "download_source",
            "java.selection",
            "java.auto_download",
            "max_memory_mb",
            "min_memory_mb",
            "extra_jvm_args",
            "isolate_versions",
            "show_game_log",
            "max_concurrent_downloads",
            "connect_timeout_secs",
            "read_timeout_secs",
            "download_retries",
            "progress_slots",
            "window_width",
            "window_height",
            "fullscreen",
            "msa_client_id",
            "curseforge_api_key",
            "native_libs.lwjgl",
            "native_libs.lwjgl_path",
            "native_libs.openal",
            "native_libs.openal_path",
        ]
    }
}

fn apply_key_to_toml_doc(doc: &mut DocumentMut, key: &str, cfg: &Config) {
    match key {
        "language" => {
            doc["language"] = toml_edit::value(cfg.language.to_string());
        }
        "data_dir" => match &cfg.data_dir {
            Some(p) => doc["data_dir"] = toml_edit::value(p.display().to_string()),
            None => {
                doc.remove("data_dir");
            }
        },
        "download_source" => {
            doc["download_source"] = toml_edit::value(cfg.download_source.to_string());
        }
        "java" | "java.selection" | "java_path" => {
            doc.remove("java_path");
            ensure_table(doc, "java")["selection"] = toml_edit::value(cfg.java.selection.clone());
        }
        "java.auto_download" | "java_auto_download" => {
            ensure_table(doc, "java")["auto_download"] = toml_edit::value(cfg.java.auto_download);
        }
        "max_memory_mb" => {
            doc["max_memory_mb"] = toml_edit::value(cfg.max_memory_mb as i64);
        }
        "min_memory_mb" => {
            doc["min_memory_mb"] = toml_edit::value(cfg.min_memory_mb as i64);
        }
        "extra_jvm_args" => {
            let mut arr = Array::new();
            for arg in &cfg.extra_jvm_args {
                arr.push(arg.as_str());
            }
            doc["extra_jvm_args"] = Item::Value(Value::Array(arr));
        }
        "isolate_versions" => {
            doc["isolate_versions"] = toml_edit::value(cfg.isolate_versions);
        }
        "show_game_log" => {
            doc["show_game_log"] = toml_edit::value(cfg.show_game_log);
        }
        "max_concurrent_downloads" => {
            doc["max_concurrent_downloads"] =
                toml_edit::value(cfg.max_concurrent_downloads as i64);
        }
        "connect_timeout_secs" => {
            doc["connect_timeout_secs"] = toml_edit::value(cfg.connect_timeout_secs as i64);
        }
        "read_timeout_secs" => {
            doc["read_timeout_secs"] = toml_edit::value(cfg.read_timeout_secs as i64);
        }
        "download_retries" => {
            doc["download_retries"] = toml_edit::value(cfg.download_retries as i64);
        }
        "progress_slots" => {
            doc["progress_slots"] = toml_edit::value(cfg.progress_slots as i64);
        }
        "window_width" => match cfg.window_width {
            Some(w) => doc["window_width"] = toml_edit::value(w as i64),
            None => {
                doc.remove("window_width");
            }
        },
        "window_height" => match cfg.window_height {
            Some(h) => doc["window_height"] = toml_edit::value(h as i64),
            None => {
                doc.remove("window_height");
            }
        },
        "fullscreen" => {
            doc["fullscreen"] = toml_edit::value(cfg.fullscreen);
        }
        "msa_client_id" => match &cfg.msa_client_id {
            Some(id) => doc["msa_client_id"] = toml_edit::value(id.clone()),
            None => {
                doc.remove("msa_client_id");
            }
        },
        "curseforge_api_key" => match &cfg.curseforge_api_key {
            Some(k) => doc["curseforge_api_key"] = toml_edit::value(k.clone()),
            None => {
                doc.remove("curseforge_api_key");
            }
        },
        "native_libs.lwjgl" => {
            ensure_table(doc, "native_libs")["lwjgl"] =
                toml_edit::value(cfg.native_libs.lwjgl.to_string());
        }
        "native_libs.lwjgl_path" => match &cfg.native_libs.lwjgl_path {
            Some(p) => {
                ensure_table(doc, "native_libs")["lwjgl_path"] =
                    toml_edit::value(p.display().to_string());
            }
            None => {
                if let Some(tbl) = doc.get_mut("native_libs").and_then(Item::as_table_mut) {
                    tbl.remove("lwjgl_path");
                }
            }
        },
        "native_libs.openal" => {
            ensure_table(doc, "native_libs")["openal"] =
                toml_edit::value(cfg.native_libs.openal.to_string());
        }
        "native_libs.openal_path" => match &cfg.native_libs.openal_path {
            Some(p) => {
                ensure_table(doc, "native_libs")["openal_path"] =
                    toml_edit::value(p.display().to_string());
            }
            None => {
                if let Some(tbl) = doc.get_mut("native_libs").and_then(Item::as_table_mut) {
                    tbl.remove("openal_path");
                }
            }
        },
        _ => {}
    }
}

fn ensure_table<'a>(doc: &'a mut DocumentMut, name: &str) -> &'a mut Table {
    if !doc.contains_table(name) {
        doc[name] = Item::Table(Table::new());
    }
    doc[name]
        .as_table_mut()
        .expect("table ensured above")
}

fn toml_quote(s: &str) -> String {
    Value::from(s).to_string()
}

fn parse_bool(key: &str, value: &str) -> Result<bool> {
    match value.to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" | "on" => Ok(true),
        "false" | "0" | "no" | "off" => Ok(false),
        _ => Err(WmlError::Config(format!(
            "{key} must be a boolean (true/false), got '{value}'"
        ))),
    }
}

fn parse_opt_u32(key: &str, value: &str) -> Result<Option<u32>> {
    if value.is_empty() || value.eq_ignore_ascii_case("none") {
        return Ok(None);
    }
    let parsed: u32 = value
        .parse()
        .map_err(|_| WmlError::Config(format!("{key} must be an integer, got '{value}'")))?;
    Ok(Some(parsed))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toml_edit_preserves_user_comments_and_formatting() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("config.toml");
        let initial = r#"# My custom launcher header comment
schema_version = 1
language = "zh" # keep inline comment
max_memory_mb = 2048 # default ram

# Custom Java template section
[java]
selection = "auto" # system default
auto_download = true
"#;
        fs::write(&path, initial).expect("write");

        let updated = Config::update_key_in_file(&path, "max_memory_mb", "4096", CommentLocale::Zh)
            .expect("update ram");
        assert_eq!(updated.max_memory_mb, 4096);

        let updated2 = Config::update_key_in_file(&path, "java.selection", "21", CommentLocale::Zh)
            .expect("update java");
        assert_eq!(updated2.java.selection, "21");

        let raw = fs::read_to_string(&path).expect("read");
        assert!(raw.contains("# My custom launcher header comment"));
        assert!(raw.contains("# keep inline comment"));
        assert!(raw.contains("# Custom Java template section"));
        assert!(raw.contains("max_memory_mb = 4096"));
        assert!(raw.contains("selection = \"21\""));
    }

    #[test]
    fn renders_bilingual_commented_templates() {
        let cfg = Config::default();
        let zh_doc = cfg.render_commented_toml(CommentLocale::Zh);
        assert!(zh_doc.contains("WML 主配置文件"));
        assert!(zh_doc.contains("[java]"));
        let parsed_zh: Config = toml::from_str(&zh_doc).expect("valid zh toml");
        assert_eq!(parsed_zh.schema_version, 1);

        let en_doc = cfg.render_commented_toml(CommentLocale::En);
        assert!(en_doc.contains("WML Primary Configuration"));
        assert!(en_doc.contains("[java]"));
        let parsed_en: Config = toml::from_str(&en_doc).expect("valid en toml");
        assert_eq!(parsed_en.schema_version, 1);
    }

    #[test]
    fn toml_edit_preserves_comments_for_download_and_progress_keys() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("config.toml");
        let initial = r#"# User download tuning notes
schema_version = 1
max_concurrent_downloads = 12 # default parallel streams
connect_timeout_secs = 15 # TCP/TLS handshake
read_timeout_secs = 30 # idle read limit
download_retries = 3 # retry budget
progress_slots = 5 # active lines
"#;
        fs::write(&path, initial).expect("write");

        let c = Config::update_key_in_file(&path, "max_concurrent_downloads", "16", CommentLocale::Zh).unwrap();
        assert_eq!(c.max_concurrent_downloads, 16);
        let c = Config::update_key_in_file(&path, "connect_timeout_secs", "20", CommentLocale::Zh).unwrap();
        assert_eq!(c.connect_timeout_secs, 20);
        let c = Config::update_key_in_file(&path, "read_timeout_secs", "45", CommentLocale::Zh).unwrap();
        assert_eq!(c.read_timeout_secs, 45);
        let c = Config::update_key_in_file(&path, "download_retries", "5", CommentLocale::Zh).unwrap();
        assert_eq!(c.download_retries, 5);
        let c = Config::update_key_in_file(&path, "progress_slots", "7", CommentLocale::Zh).unwrap();
        assert_eq!(c.progress_slots, 7);

        let raw = fs::read_to_string(&path).expect("read");
        assert!(raw.contains("# User download tuning notes"));
        assert!(raw.contains("max_concurrent_downloads = 16"));
        assert!(raw.contains("connect_timeout_secs = 20"));
        assert!(raw.contains("read_timeout_secs = 45"));
        assert!(raw.contains("download_retries = 5"));
        assert!(raw.contains("progress_slots = 7"));

        // Out-of-range values are rejected
        assert!(Config::update_key_in_file(&path, "progress_slots", "20", CommentLocale::Zh).is_err());
        assert!(Config::update_key_in_file(&path, "download_retries", "0", CommentLocale::Zh).is_err());
    }

    #[test]
    fn rejects_third_party_download_source() {
        let mut cfg = Config::default();
        assert!(cfg.set_key("download_source", "official").is_ok());
        assert!(cfg.set_key("download_source", "bmclapi").is_err());
    }
}

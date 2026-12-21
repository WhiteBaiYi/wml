use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use toml_edit::{DocumentMut, Item, Table, Value};

use crate::config::atomic::atomic_write_str;
use crate::config::{CommentLocale, Config, InstanceOverrides, JavaPreference};
use crate::error::{Result, WmlError};
use crate::launch::{InstanceNativeLibsConfig, NativeLibOverride};

pub const INSTANCE_CONFIG_SCHEMA_VERSION: u32 = 1;

fn default_schema_version() -> u32 {
    INSTANCE_CONFIG_SCHEMA_VERSION
}

fn default_auto() -> String {
    "auto".to_string()
}

/// Instance-level `[java]` section inside `versions/<instance>/instance.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct InstanceJavaConfig {
    /// `"auto"` (follow global template / system default & auto-match), major version (`"8"`, `"17"`, `"21"`),
    /// or explicit Java executable path.
    #[serde(default = "default_auto")]
    pub selection: String,
    /// Optional override for automatic official Java runtime downloads (`None` inherits global config).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auto_download: Option<bool>,
}

impl Default for InstanceJavaConfig {
    fn default() -> Self {
        Self {
            selection: default_auto(),
            auto_download: None,
        }
    }
}

/// Minecraft 1.20+ Quick Play configuration stored under `[quick_play]` in `instance.toml`.
///
/// At most ONE target (`qpWorld`, `qpServerAddress`, or `qpRealmsID`) may be active at once.
/// `qpServerAddress` is also supported on pre-1.20 Minecraft versions via `--server` / `--port`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct QuickPlayConfig {
    #[serde(
        rename = "qpLogFile",
        alias = "qp_log_file",
        alias = "log_file",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub qp_log_file: Option<String>,
    #[serde(
        rename = "qpWorld",
        alias = "qp_world",
        alias = "world",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub qp_world: Option<String>,
    #[serde(
        rename = "qpServerAddress",
        alias = "qp_server_address",
        alias = "server",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub qp_server_address: Option<String>,
    #[serde(
        rename = "qpRealmsID",
        alias = "qp_realms_id",
        alias = "realms",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub qp_realms_id: Option<String>,
}

impl QuickPlayConfig {
    pub fn is_empty(&self) -> bool {
        self.qp_log_file.is_none()
            && self.qp_world.is_none()
            && self.qp_server_address.is_none()
            && self.qp_realms_id.is_none()
    }

    /// Validates that at most one Quick Play target (`qpWorld`, `qpServerAddress`, `qpRealmsID`) is configured.
    pub fn validate(&self) -> Result<()> {
        let count = usize::from(
            self.qp_world
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false),
        ) + usize::from(
            self.qp_server_address
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false),
        ) + usize::from(
            self.qp_realms_id
                .as_deref()
                .map(|s| !s.trim().is_empty())
                .unwrap_or(false),
        );
        if count > 1 {
            return Err(WmlError::Config(
                "Invalid Quick Play configuration: only one of qpWorld, qpServerAddress, or qpRealmsID may be set."
                    .into(),
            ));
        }
        Ok(())
    }
}

/// Per-instance configuration file stored at `versions/<instance>/instance.toml`.
///
/// Generated automatically from the global `config.toml` `[java]` template when creating
/// an instance, and directly editable by users or via `wml inst edit`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct InstanceConfig {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub java: InstanceJavaConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_memory_mb: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_memory_mb: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_jvm_args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isolated: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub game_dir: Option<PathBuf>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_height: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fullscreen: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fullscreen_width: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fullscreen_height: Option<u32>,
    /// Official Minecraft 26.4+ graphics backend: `"default"`, `"vulkan"`, or `"opengl"`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub graphics_backend: Option<String>,
    /// Official Minecraft 26.4+ `--vulkanValidation` flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vulkan_validation: Option<bool>,
    /// Official Minecraft 26.4+ `--renderDebugLabels` flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub render_debug_labels: Option<bool>,
    /// Official Minecraft `--demo` flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub demo: Option<bool>,
    /// Official Minecraft `--disableMultiplayer` flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disable_multiplayer: Option<bool>,
    /// Official Minecraft `--disableChat` flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disable_chat: Option<bool>,
    /// Official Minecraft `--jfrProfile` flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jfr_profile: Option<bool>,
    /// Official Minecraft SOCKS proxy `--proxyHost`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_host: Option<String>,
    /// Official Minecraft SOCKS proxy `--proxyPort`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proxy_port: Option<u16>,
    /// Optional extra arguments passed directly to the Minecraft client (`Main`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra_game_args: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "InstanceNativeLibsConfig::is_empty")]
    pub native_libs: InstanceNativeLibsConfig,
    #[serde(default, skip_serializing_if = "QuickPlayConfig::is_empty")]
    pub quick_play: QuickPlayConfig,
}

impl Default for InstanceConfig {
    fn default() -> Self {
        Self {
            schema_version: INSTANCE_CONFIG_SCHEMA_VERSION,
            java: InstanceJavaConfig::default(),
            max_memory_mb: None,
            min_memory_mb: None,
            extra_jvm_args: None,
            isolated: None,
            game_dir: None,
            window_width: None,
            window_height: None,
            fullscreen: None,
            fullscreen_width: None,
            fullscreen_height: None,
            graphics_backend: None,
            vulkan_validation: None,
            render_debug_labels: None,
            demo: None,
            disable_multiplayer: None,
            disable_chat: None,
            jfr_profile: None,
            proxy_host: None,
            proxy_port: None,
            extra_game_args: None,
            native_libs: InstanceNativeLibsConfig::default(),
            quick_play: QuickPlayConfig::default(),
        }
    }
}

#[derive(Debug, Default, Clone)]
pub struct NativeLibsPatch {
    pub lwjgl: Option<NativeLibOverride>,
    pub openal: Option<NativeLibOverride>,
}

#[derive(Debug, Default, Clone)]
pub struct QuickPlayPatch {
    /// `Some(Some(v))` sets `qpLogFile`; `Some(None)` clears it; `None` leaves unchanged.
    pub qp_log_file: Option<Option<String>>,
    /// `Some(Some(v))` sets `qpWorld` and clears other targets; `Some(None)` clears it.
    pub qp_world: Option<Option<String>>,
    /// `Some(Some(v))` sets `qpServerAddress` and clears other targets; `Some(None)` clears it.
    pub qp_server_address: Option<Option<String>>,
    /// `Some(Some(v))` sets `qpRealmsID` and clears other targets; `Some(None)` clears it.
    pub qp_realms_id: Option<Option<String>>,
    /// When true, clears all Quick Play settings.
    pub clear_all: bool,
}

#[derive(Debug, Default, Clone)]
pub struct InstanceConfigPatch {
    pub java_selection: Option<String>,
    pub java_auto_download: Option<Option<bool>>,
    pub max_memory_mb: Option<Option<u32>>,
    pub min_memory_mb: Option<Option<u32>>,
    pub extra_jvm_args: Option<Option<Vec<String>>>,
    pub isolated: Option<bool>,
    pub game_dir: Option<Option<PathBuf>>,
    pub window_width: Option<Option<u32>>,
    pub window_height: Option<Option<u32>>,
    pub fullscreen: Option<Option<bool>>,
    pub fullscreen_width: Option<Option<u32>>,
    pub fullscreen_height: Option<Option<u32>>,
    pub graphics_backend: Option<Option<String>>,
    pub vulkan_validation: Option<Option<bool>>,
    pub render_debug_labels: Option<Option<bool>>,
    pub demo: Option<Option<bool>>,
    pub disable_multiplayer: Option<Option<bool>>,
    pub disable_chat: Option<Option<bool>>,
    pub jfr_profile: Option<Option<bool>>,
    pub proxy_host: Option<Option<String>>,
    pub proxy_port: Option<Option<u16>>,
    pub extra_game_args: Option<Option<Vec<String>>>,
    pub native_libs: Option<NativeLibsPatch>,
    pub quick_play: Option<QuickPlayPatch>,
}

impl InstanceConfig {
    /// Creates an instance config seeded from the global `config.toml` `[java]` template.
    pub fn from_global_template(
        global: &Config,
        java_override: Option<&str>,
        isolated: bool,
    ) -> Self {
        let selection = java_override
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| global.java.selection.clone());
        Self {
            schema_version: INSTANCE_CONFIG_SCHEMA_VERSION,
            java: InstanceJavaConfig {
                selection: if selection.trim().is_empty() {
                    "auto".to_string()
                } else {
                    selection
                },
                auto_download: None,
            },
            max_memory_mb: None,
            min_memory_mb: None,
            extra_jvm_args: None,
            isolated: Some(isolated),
            game_dir: None,
            window_width: None,
            window_height: None,
            fullscreen: None,
            fullscreen_width: None,
            fullscreen_height: None,
            graphics_backend: None,
            vulkan_validation: None,
            render_debug_labels: None,
            demo: None,
            disable_multiplayer: None,
            disable_chat: None,
            jfr_profile: None,
            proxy_host: None,
            proxy_port: None,
            extra_game_args: None,
            native_libs: InstanceNativeLibsConfig::default(),
            quick_play: QuickPlayConfig::default(),
        }
    }

    pub fn load_if_exists(path: &Path) -> Result<Option<Self>> {
        if !path.is_file() {
            return Ok(None);
        }
        let raw = fs::read_to_string(path).map_err(|e| WmlError::io_path(path, e))?;
        let mut cfg: Self = toml::from_str(&raw).map_err(|e| {
            WmlError::Config(format!(
                "Failed to parse instance config '{}': {e}",
                path.display()
            ))
        })?;
        if cfg.schema_version == 0 {
            cfg.schema_version = INSTANCE_CONFIG_SCHEMA_VERSION;
        }
        if cfg.java.selection.trim().is_empty() {
            cfg.java.selection = "auto".to_string();
        }
        Ok(Some(cfg))
    }

    pub fn to_overrides(&self) -> InstanceOverrides {
        let pref = JavaPreference::parse(&self.java.selection);
        InstanceOverrides {
            java: if pref.is_auto() { None } else { Some(pref) },
            java_auto_download: self.java.auto_download,
            max_memory_mb: self.max_memory_mb,
            min_memory_mb: self.min_memory_mb,
            extra_jvm_args: self.extra_jvm_args.clone(),
            isolated: self.isolated,
            game_dir: self.game_dir.clone(),
            window_width: self.window_width,
            window_height: self.window_height,
            fullscreen: self.fullscreen,
            fullscreen_width: self.fullscreen_width,
            fullscreen_height: self.fullscreen_height,
            graphics_backend: self.graphics_backend.clone(),
            vulkan_validation: self.vulkan_validation,
            render_debug_labels: self.render_debug_labels,
            demo: self.demo,
            disable_multiplayer: self.disable_multiplayer,
            disable_chat: self.disable_chat,
            jfr_profile: self.jfr_profile,
            proxy_host: self.proxy_host.clone(),
            proxy_port: self.proxy_port,
            extra_game_args: self.extra_game_args.clone(),
            native_libs: self.native_libs.clone(),
            quick_play: self.quick_play.clone(),
        }
    }

    pub fn render_commented_toml(&self, lang: CommentLocale) -> String {
        let mem_line = match self.max_memory_mb {
            Some(mb) => format!("max_memory_mb = {mb}"),
            None => match lang {
                CommentLocale::Zh => "# max_memory_mb = 4096  # 可选：覆盖全局最大堆内存（MiB）".into(),
                CommentLocale::En => "# max_memory_mb = 4096  # Optional: override global max heap (MiB)".into(),
            },
        };
        let isolated_line = match self.isolated {
            Some(v) => format!("isolated = {v}"),
            None => "isolated = true".into(),
        };
        let auto_dl_line = match self.java.auto_download {
            Some(v) => format!("auto_download = {v}"),
            None => match lang {
                CommentLocale::Zh => "# auto_download = true  # 留空则继承主配置 config.toml 中的设置".into(),
                CommentLocale::En => "# auto_download = true  # Leave commented to inherit global config.toml".into(),
            },
        };
        let sel_quoted = Value::from(self.java.selection.as_str()).to_string();

        match lang {
            CommentLocale::Zh => format!(
                r#"# WML 实例配置文件 (instance.toml)
# 新建实例时自动基于主配置 config.toml 的默认模板生成，可直接手动编辑。
schema_version = {schema_version}

# 是否启用实例版本隔离
{isolated_line}

# 实例级内存覆盖
{mem_line}

[java]
# 实例级 Java 选择策略（覆盖全局 config.toml）：
#   "auto"          - 自动匹配版本所需 Java（优先托管官方运行时与系统默认 Java）
#   "8" / "17" / "21" - 指定主版本号
#   "/path/to/java" - 指定具体 Java 可执行文件路径
selection = {sel_quoted}
{auto_dl_line}
"#,
                schema_version = INSTANCE_CONFIG_SCHEMA_VERSION,
            ),
            CommentLocale::En => format!(
                r#"# WML Instance Configuration (instance.toml)
# Generated from the default template in config.toml; edit freely or use `wml inst set`.
schema_version = {schema_version}

# Isolate game files inside this instance directory
{isolated_line}

# Optional instance-level memory override
{mem_line}

[java]
# Instance-level Java selection (overrides global config.toml):
#   "auto"          - Auto-match required version using managed runtimes or system default Java
#   "8" / "17" / "21" - Pin to a specific major Java version
#   "/path/to/java" - Explicit path to a Java executable
selection = {sel_quoted}
{auto_dl_line}
"#,
                schema_version = INSTANCE_CONFIG_SCHEMA_VERSION,
            ),
        }
    }

    pub fn save_with_comments(&self, path: &Path, lang: CommentLocale) -> Result<()> {
        atomic_write_str(path, &self.render_commented_toml(lang))
    }

    /// Patches `instance.toml` in-place via `toml_edit`, preserving user comments and formatting.
    pub fn patch_file(
        path: &Path,
        patch: &InstanceConfigPatch,
        global: &Config,
        default_isolated: bool,
        lang: CommentLocale,
    ) -> Result<Self> {
        let base = Self::load_if_exists(path)?
            .unwrap_or_else(|| Self::from_global_template(global, None, default_isolated));
        let existing_text = if path.is_file() {
            fs::read_to_string(path).map_err(|e| WmlError::io_path(path, e))?
        } else {
            base.render_commented_toml(lang)
        };

        let mut doc: DocumentMut = existing_text.parse().map_err(|e| {
            WmlError::Config(format!(
                "Failed to parse instance TOML '{}': {e}",
                path.display()
            ))
        })?;
        if doc.get("schema_version").is_none() {
            doc["schema_version"] = toml_edit::value(INSTANCE_CONFIG_SCHEMA_VERSION as i64);
        }

        if let Some(sel) = &patch.java_selection {
            let normalized = if sel.trim().is_empty() || sel.trim().eq_ignore_ascii_case("auto") {
                "auto".to_string()
            } else {
                sel.trim().to_string()
            };
            ensure_table(&mut doc, "java")["selection"] = toml_edit::value(normalized);
        }
        if let Some(auto_dl) = patch.java_auto_download {
            match auto_dl {
                Some(v) => {
                    ensure_table(&mut doc, "java")["auto_download"] = toml_edit::value(v);
                }
                None => {
                    if let Some(tbl) = doc.get_mut("java").and_then(Item::as_table_mut) {
                        tbl.remove("auto_download");
                    }
                }
            }
        }
        if let Some(mem) = patch.max_memory_mb {
            match mem {
                Some(mb) => {
                    if mb < 256 {
                        return Err(WmlError::Config(
                            "max_memory_mb must be at least 256".into(),
                        ));
                    }
                    doc["max_memory_mb"] = toml_edit::value(mb as i64);
                }
                None => {
                    doc.remove("max_memory_mb");
                }
            }
        }
        if let Some(min_mem) = patch.min_memory_mb {
            match min_mem {
                Some(mb) => {
                    if mb < 64 {
                        return Err(WmlError::Config(
                            "min_memory_mb must be at least 64".into(),
                        ));
                    }
                    doc["min_memory_mb"] = toml_edit::value(mb as i64);
                }
                None => {
                    doc.remove("min_memory_mb");
                }
            }
        }
        if let Some(jvm_args) = &patch.extra_jvm_args {
            match jvm_args {
                Some(args) => {
                    let mut arr = toml_edit::Array::new();
                    for a in args {
                        arr.push(a.as_str());
                    }
                    doc["extra_jvm_args"] = Item::Value(Value::Array(arr));
                }
                None => {
                    doc.remove("extra_jvm_args");
                }
            }
        }
        if let Some(iso) = patch.isolated {
            doc["isolated"] = toml_edit::value(iso);
        }
        if let Some(gd) = &patch.game_dir {
            match gd {
                Some(path) => doc["game_dir"] = toml_edit::value(path.display().to_string()),
                None => {
                    doc.remove("game_dir");
                }
            }
        }
        if let Some(w) = patch.window_width {
            match w {
                Some(px) => doc["window_width"] = toml_edit::value(px as i64),
                None => {
                    doc.remove("window_width");
                }
            }
        }
        if let Some(h) = patch.window_height {
            match h {
                Some(px) => doc["window_height"] = toml_edit::value(px as i64),
                None => {
                    doc.remove("window_height");
                }
            }
        }
        if let Some(fs) = patch.fullscreen {
            match fs {
                Some(v) => doc["fullscreen"] = toml_edit::value(v),
                None => {
                    doc.remove("fullscreen");
                }
            }
        }
        if let Some(fw) = patch.fullscreen_width {
            match fw {
                Some(px) => doc["fullscreen_width"] = toml_edit::value(px as i64),
                None => {
                    doc.remove("fullscreen_width");
                }
            }
        }
        if let Some(fh) = patch.fullscreen_height {
            match fh {
                Some(px) => doc["fullscreen_height"] = toml_edit::value(px as i64),
                None => {
                    doc.remove("fullscreen_height");
                }
            }
        }
        if let Some(gb) = &patch.graphics_backend {
            match gb {
                Some(v) => {
                    let norm = v.trim().to_ascii_lowercase();
                    match norm.as_str() {
                        "" | "default" | "auto" | "inherit" => {
                            doc.remove("graphics_backend");
                        }
                        "vulkan" | "opengl" => {
                            doc["graphics_backend"] = toml_edit::value(norm);
                        }
                        other => {
                            return Err(WmlError::Config(format!(
                                "Unsupported graphics_backend '{other}'. Expected 'default', 'vulkan', or 'opengl'."
                            )));
                        }
                    }
                }
                None => {
                    doc.remove("graphics_backend");
                }
            }
        }
        for (key, opt) in [
            ("vulkan_validation", patch.vulkan_validation),
            ("render_debug_labels", patch.render_debug_labels),
            ("demo", patch.demo),
            ("disable_multiplayer", patch.disable_multiplayer),
            ("disable_chat", patch.disable_chat),
            ("jfr_profile", patch.jfr_profile),
        ] {
            if let Some(val_opt) = opt {
                match val_opt {
                    Some(true) => doc[key] = toml_edit::value(true),
                    Some(false) | None => {
                        doc.remove(key);
                    }
                }
            }
        }
        if let Some(ph) = &patch.proxy_host {
            match ph {
                Some(host) if !host.trim().is_empty() => {
                    doc["proxy_host"] = toml_edit::value(host.trim());
                }
                _ => {
                    doc.remove("proxy_host");
                }
            }
        }
        if let Some(pp) = patch.proxy_port {
            match pp {
                Some(port) if port > 0 => {
                    doc["proxy_port"] = toml_edit::value(port as i64);
                }
                _ => {
                    doc.remove("proxy_port");
                }
            }
        }
        if let Some(game_args) = &patch.extra_game_args {
            match game_args {
                Some(args) if !args.is_empty() => {
                    let mut arr = toml_edit::Array::new();
                    for a in args {
                        arr.push(a.as_str());
                    }
                    doc["extra_game_args"] = Item::Value(Value::Array(arr));
                }
                _ => {
                    doc.remove("extra_game_args");
                }
            }
        }
        if let Some(libs_patch) = &patch.native_libs {
            if let Some(lwjgl_ovr) = &libs_patch.lwjgl {
                match lwjgl_ovr {
                    NativeLibOverride::Inherit => {
                        if let Some(tbl) = doc.get_mut("native_libs").and_then(Item::as_table_mut) {
                            tbl.remove("lwjgl");
                            tbl.remove("lwjgl_path");
                        }
                    }
                    NativeLibOverride::Bundled => {
                        let tbl = ensure_table(&mut doc, "native_libs");
                        tbl["lwjgl"] = toml_edit::value("bundled");
                        tbl.remove("lwjgl_path");
                    }
                    NativeLibOverride::System => {
                        let tbl = ensure_table(&mut doc, "native_libs");
                        tbl["lwjgl"] = toml_edit::value("system");
                        tbl.remove("lwjgl_path");
                    }
                    NativeLibOverride::Custom(p) => {
                        let tbl = ensure_table(&mut doc, "native_libs");
                        tbl["lwjgl"] = toml_edit::value("custom");
                        tbl["lwjgl_path"] = toml_edit::value(p.display().to_string());
                    }
                }
            }
            if let Some(openal_ovr) = &libs_patch.openal {
                match openal_ovr {
                    NativeLibOverride::Inherit => {
                        if let Some(tbl) = doc.get_mut("native_libs").and_then(Item::as_table_mut) {
                            tbl.remove("openal");
                            tbl.remove("openal_path");
                        }
                    }
                    NativeLibOverride::Bundled => {
                        let tbl = ensure_table(&mut doc, "native_libs");
                        tbl["openal"] = toml_edit::value("bundled");
                        tbl.remove("openal_path");
                    }
                    NativeLibOverride::System => {
                        let tbl = ensure_table(&mut doc, "native_libs");
                        tbl["openal"] = toml_edit::value("system");
                        tbl.remove("openal_path");
                    }
                    NativeLibOverride::Custom(p) => {
                        let tbl = ensure_table(&mut doc, "native_libs");
                        tbl["openal"] = toml_edit::value("custom");
                        tbl["openal_path"] = toml_edit::value(p.display().to_string());
                    }
                }
            }
            remove_table_if_empty(&mut doc, "native_libs");
        }
        if let Some(qp_patch) = &patch.quick_play {
            let set_targets = usize::from(matches!(qp_patch.qp_world, Some(Some(_))))
                + usize::from(matches!(qp_patch.qp_server_address, Some(Some(_))))
                + usize::from(matches!(qp_patch.qp_realms_id, Some(Some(_))));
            if set_targets > 1 {
                return Err(WmlError::Config(
                    "Quick Play allows only one of qpWorld, qpServerAddress, or qpRealmsID at a time."
                        .into(),
                ));
            }
            if qp_patch.clear_all {
                doc.remove("quick_play");
            } else {
                if let Some(log_opt) = &qp_patch.qp_log_file {
                    match log_opt {
                        Some(v) => {
                            ensure_table(&mut doc, "quick_play")["qpLogFile"] =
                                toml_edit::value(v.trim());
                        }
                        None => {
                            if let Some(tbl) =
                                doc.get_mut("quick_play").and_then(Item::as_table_mut)
                            {
                                tbl.remove("qpLogFile");
                            }
                        }
                    }
                }
                if let Some(world_opt) = &qp_patch.qp_world {
                    match world_opt {
                        Some(v) => {
                            let tbl = ensure_table(&mut doc, "quick_play");
                            tbl["qpWorld"] = toml_edit::value(v.trim());
                            tbl.remove("qpServerAddress");
                            tbl.remove("qpRealmsID");
                        }
                        None => {
                            if let Some(tbl) =
                                doc.get_mut("quick_play").and_then(Item::as_table_mut)
                            {
                                tbl.remove("qpWorld");
                            }
                        }
                    }
                }
                if let Some(server_opt) = &qp_patch.qp_server_address {
                    match server_opt {
                        Some(v) => {
                            let tbl = ensure_table(&mut doc, "quick_play");
                            tbl["qpServerAddress"] = toml_edit::value(v.trim());
                            tbl.remove("qpWorld");
                            tbl.remove("qpRealmsID");
                        }
                        None => {
                            if let Some(tbl) =
                                doc.get_mut("quick_play").and_then(Item::as_table_mut)
                            {
                                tbl.remove("qpServerAddress");
                            }
                        }
                    }
                }
                if let Some(realms_opt) = &qp_patch.qp_realms_id {
                    match realms_opt {
                        Some(v) => {
                            let tbl = ensure_table(&mut doc, "quick_play");
                            tbl["qpRealmsID"] = toml_edit::value(v.trim());
                            tbl.remove("qpWorld");
                            tbl.remove("qpServerAddress");
                        }
                        None => {
                            if let Some(tbl) =
                                doc.get_mut("quick_play").and_then(Item::as_table_mut)
                            {
                                tbl.remove("qpRealmsID");
                            }
                        }
                    }
                }
                remove_table_if_empty(&mut doc, "quick_play");
            }
        }

        atomic_write_str(path, &doc.to_string())?;
        Self::load_if_exists(path)?.ok_or_else(|| {
            WmlError::Config(format!("Failed to reload '{}'", path.display()))
        })
    }
}

fn ensure_table<'a>(doc: &'a mut DocumentMut, name: &str) -> &'a mut Table {
    if !doc.contains_table(name) {
        doc[name] = Item::Table(Table::new());
    }
    doc[name].as_table_mut().expect("table ensured above")
}

fn remove_table_if_empty(doc: &mut DocumentMut, name: &str) {
    let is_empty = doc
        .get(name)
        .and_then(Item::as_table)
        .map(|t| t.is_empty())
        .unwrap_or(false);
    if is_empty {
        doc.remove(name);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn instance_toml_preserves_comments_when_patched() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("instance.toml");
        let global = Config::default();

        let initial = InstanceConfig::from_global_template(&global, None, true);
        initial.save_with_comments(&path, CommentLocale::Zh).expect("save");

        let patched = InstanceConfig::patch_file(
            &path,
            &InstanceConfigPatch {
                java_selection: Some("21".into()),
                max_memory_mb: Some(Some(6144)),
                ..Default::default()
            },
            &global,
            true,
            CommentLocale::Zh,
        )
        .expect("patch");
        assert_eq!(patched.java.selection, "21");
        assert_eq!(patched.max_memory_mb, Some(6144));

        let raw = fs::read_to_string(&path).expect("read");
        assert!(raw.contains("# WML 实例配置文件 (instance.toml)"));
        assert!(raw.contains("selection = \"21\""));
        assert!(raw.contains("max_memory_mb = 6144"));
    }

    #[test]
    fn patches_native_libs_and_quick_play_preserving_comments_and_enforcing_exclusivity() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("instance.toml");
        let global = Config::default();

        let initial = InstanceConfig::from_global_template(&global, None, true);
        initial.save_with_comments(&path, CommentLocale::En).expect("save");

        let custom_dir = tmp.path().join("custom-lwjgl");
        let custom_al = tmp.path().join("OpenAL32.dll");

        // Patch [native_libs]
        let cfg1 = InstanceConfig::patch_file(
            &path,
            &InstanceConfigPatch {
                native_libs: Some(NativeLibsPatch {
                    lwjgl: Some(NativeLibOverride::Custom(custom_dir.clone())),
                    openal: Some(NativeLibOverride::Custom(custom_al.clone())),
                }),
                ..Default::default()
            },
            &global,
            true,
            CommentLocale::En,
        )
        .expect("patch libs");
        assert_eq!(
            cfg1.native_libs.lwjgl,
            Some(crate::launch::NativeLibMode::Custom)
        );
        assert_eq!(cfg1.native_libs.lwjgl_path, Some(custom_dir));
        assert_eq!(
            cfg1.native_libs.openal,
            Some(crate::launch::NativeLibMode::Custom)
        );
        assert_eq!(cfg1.native_libs.openal_path, Some(custom_al));

        // Patch [quick_play] with world + log file
        let cfg2 = InstanceConfig::patch_file(
            &path,
            &InstanceConfigPatch {
                quick_play: Some(QuickPlayPatch {
                    qp_log_file: Some(Some("quickplay.json".into())),
                    qp_world: Some(Some("MySurvival".into())),
                    ..Default::default()
                }),
                ..Default::default()
            },
            &global,
            true,
            CommentLocale::En,
        )
        .expect("patch qp world");
        assert_eq!(cfg2.quick_play.qp_log_file.as_deref(), Some("quickplay.json"));
        assert_eq!(cfg2.quick_play.qp_world.as_deref(), Some("MySurvival"));
        assert!(cfg2.quick_play.qp_server_address.is_none());

        // Setting server automatically replaces world (mutual exclusion)
        let cfg3 = InstanceConfig::patch_file(
            &path,
            &InstanceConfigPatch {
                quick_play: Some(QuickPlayPatch {
                    qp_server_address: Some(Some("mc.example.com:25565".into())),
                    ..Default::default()
                }),
                ..Default::default()
            },
            &global,
            true,
            CommentLocale::En,
        )
        .expect("patch qp server");
        assert!(cfg3.quick_play.qp_world.is_none());
        assert_eq!(
            cfg3.quick_play.qp_server_address.as_deref(),
            Some("mc.example.com:25565")
        );
        assert_eq!(cfg3.quick_play.qp_log_file.as_deref(), Some("quickplay.json"));

        // Setting two targets in the same patch must fail
        let bad = InstanceConfig::patch_file(
            &path,
            &InstanceConfigPatch {
                quick_play: Some(QuickPlayPatch {
                    qp_world: Some(Some("WorldA".into())),
                    qp_realms_id: Some(Some("12345".into())),
                    ..Default::default()
                }),
                ..Default::default()
            },
            &global,
            true,
            CommentLocale::En,
        );
        assert!(bad.is_err());

        // Original comments must remain intact
        let raw = fs::read_to_string(&path).expect("read");
        assert!(raw.contains("# WML Instance Configuration (instance.toml)"));
        assert!(raw.contains("[native_libs]"));
        assert!(raw.contains("[quick_play]"));
        assert!(raw.contains("qpServerAddress = \"mc.example.com:25565\""));

        // Inherit clears [native_libs] cleanly
        let cfg4 = InstanceConfig::patch_file(
            &path,
            &InstanceConfigPatch {
                native_libs: Some(NativeLibsPatch {
                    lwjgl: Some(NativeLibOverride::Inherit),
                    openal: Some(NativeLibOverride::Inherit),
                }),
                ..Default::default()
            },
            &global,
            true,
            CommentLocale::En,
        )
        .expect("inherit libs");
        assert!(cfg4.native_libs.is_empty());
    }

    #[test]
    fn patches_official_renderer_and_client_flags_preserving_comments() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("instance.toml");
        let global = Config::default();

        let initial = InstanceConfig::from_global_template(&global, None, true);
        initial.save_with_comments(&path, CommentLocale::Zh).expect("save");

        let cfg = InstanceConfig::patch_file(
            &path,
            &InstanceConfigPatch {
                graphics_backend: Some(Some("vulkan".into())),
                vulkan_validation: Some(Some(true)),
                render_debug_labels: Some(Some(true)),
                fullscreen_width: Some(Some(1920)),
                fullscreen_height: Some(Some(1080)),
                demo: Some(Some(true)),
                disable_multiplayer: Some(Some(true)),
                disable_chat: Some(Some(true)),
                jfr_profile: Some(Some(true)),
                proxy_host: Some(Some("127.0.0.1".into())),
                proxy_port: Some(Some(1080)),
                extra_game_args: Some(Some(vec!["--tracy".into()])),
                ..Default::default()
            },
            &global,
            true,
            CommentLocale::Zh,
        )
        .expect("patch official flags");

        assert_eq!(cfg.graphics_backend.as_deref(), Some("vulkan"));
        assert_eq!(cfg.vulkan_validation, Some(true));
        assert_eq!(cfg.render_debug_labels, Some(true));
        assert_eq!(cfg.fullscreen_width, Some(1920));
        assert_eq!(cfg.fullscreen_height, Some(1080));
        assert_eq!(cfg.demo, Some(true));
        assert_eq!(cfg.disable_multiplayer, Some(true));
        assert_eq!(cfg.disable_chat, Some(true));
        assert_eq!(cfg.jfr_profile, Some(true));
        assert_eq!(cfg.proxy_host.as_deref(), Some("127.0.0.1"));
        assert_eq!(cfg.proxy_port, Some(1080));
        assert_eq!(cfg.extra_game_args, Some(vec!["--tracy".into()]));

        let raw = fs::read_to_string(&path).expect("read");
        assert!(raw.contains("# WML 实例配置文件 (instance.toml)"));
        assert!(raw.contains("graphics_backend = \"vulkan\""));

        // Invalid graphics_backend must fail cleanly
        let bad = InstanceConfig::patch_file(
            &path,
            &InstanceConfigPatch {
                graphics_backend: Some(Some("directx12".into())),
                ..Default::default()
            },
            &global,
            true,
            CommentLocale::Zh,
        );
        assert!(bad.is_err());
    }
}

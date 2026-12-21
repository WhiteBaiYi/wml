use std::fmt;
use std::path::PathBuf;

use crate::config::{Config, DownloadSource, LanguageSetting, QuickPlayConfig};
use crate::launch::{InstanceNativeLibsConfig, NativeLibsConfig};
use crate::minecraft::Instance;

/// Parsed Java selection preference (`auto`, major version like `21`, or explicit executable path).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum JavaPreference {
    #[default]
    Auto,
    Major(u32),
    Path(PathBuf),
}

impl JavaPreference {
    pub fn parse(raw: &str) -> Self {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            return Self::Auto;
        }
        if let Ok(major) = trimmed.parse::<u32>() {
            if (6..=99).contains(&major) {
                return Self::Major(major);
            }
        }
        Self::Path(PathBuf::from(trimmed))
    }

    pub fn is_auto(&self) -> bool {
        matches!(self, Self::Auto)
    }
}

impl fmt::Display for JavaPreference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Auto => write!(f, "auto"),
            Self::Major(v) => write!(f, "{v}"),
            Self::Path(p) => write!(f, "{}", p.display()),
        }
    }
}

/// Environment variables captured once at the application boundary (CLI/UI layer)
/// so `wml-core` never inspects process environment variables ad hoc.
#[derive(Debug, Clone, Default)]
pub struct EnvOverrides {
    pub lang: Option<LanguageSetting>,
    pub dir: Option<PathBuf>,
    pub msa_client_id: Option<String>,
    pub curseforge_api_key: Option<String>,
    pub java: Option<String>,
    pub max_memory_mb: Option<u32>,
    pub no_color: bool,
    pub keyring_backend: Option<String>,
}

/// Global CLI overrides captured at the boundary.
#[derive(Debug, Clone, Default)]
pub struct GlobalCliOverrides {
    pub lang: Option<LanguageSetting>,
    pub dir: Option<PathBuf>,
    pub quiet: bool,
    pub verbose: u8,
    pub no_color: bool,
}

/// Per-launch CLI overrides captured at the boundary.
#[derive(Debug, Clone, Default)]
pub struct LaunchCliOverrides {
    pub java: Option<String>,
    pub max_memory_mb: Option<u32>,
    pub isolate: Option<bool>,
    pub show_game_log: Option<bool>,
}

/// Per-instance overrides (sourced from `versions/<name>/instance.toml` and `instances.json`).
#[derive(Debug, Clone, Default)]
pub struct InstanceOverrides {
    pub java: Option<JavaPreference>,
    pub java_auto_download: Option<bool>,
    pub max_memory_mb: Option<u32>,
    pub min_memory_mb: Option<u32>,
    pub extra_jvm_args: Option<Vec<String>>,
    pub isolated: Option<bool>,
    pub game_dir: Option<PathBuf>,
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
    pub fullscreen: Option<bool>,
    pub fullscreen_width: Option<u32>,
    pub fullscreen_height: Option<u32>,
    pub graphics_backend: Option<String>,
    pub vulkan_validation: Option<bool>,
    pub render_debug_labels: Option<bool>,
    pub demo: Option<bool>,
    pub disable_multiplayer: Option<bool>,
    pub disable_chat: Option<bool>,
    pub jfr_profile: Option<bool>,
    pub proxy_host: Option<String>,
    pub proxy_port: Option<u16>,
    pub extra_game_args: Option<Vec<String>>,
    pub native_libs: InstanceNativeLibsConfig,
    pub quick_play: QuickPlayConfig,
}

/// Resolved global launcher configuration adhering to:
/// `CLI > Env > Global config.toml > Built-in defaults`.
#[derive(Debug, Clone)]
pub struct ResolvedConfig {
    pub language_setting: LanguageSetting,
    pub download_source: DownloadSource,
    pub max_memory_mb: u32,
    pub min_memory_mb: u32,
    pub extra_jvm_args: Vec<String>,
    pub isolate_versions: bool,
    pub show_game_log: bool,
    pub max_concurrent_downloads: usize,
    pub connect_timeout_secs: u64,
    pub read_timeout_secs: u64,
    pub download_retries: u32,
    pub progress_slots: usize,
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
    pub fullscreen: bool,
    pub msa_client_id: Option<String>,
    pub curseforge_api_key: Option<String>,
    pub java_preference: JavaPreference,
    pub java_auto_download: bool,
    pub prefer_keyring: bool,
}

impl ResolvedConfig {
    pub fn resolve(cli: &GlobalCliOverrides, env: &EnvOverrides, global: &Config) -> Self {
        let language_setting = cli.lang.or(env.lang).unwrap_or(global.language);
        let max_memory_mb = env.max_memory_mb.unwrap_or(global.max_memory_mb);
        let min_memory_mb = global.min_memory_mb.min(max_memory_mb);
        let msa_client_id = env
            .msa_client_id
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| global.msa_client_id.clone().filter(|s| !s.trim().is_empty()));
        let curseforge_api_key = env
            .curseforge_api_key
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                global
                    .curseforge_api_key
                    .clone()
                    .filter(|s| !s.trim().is_empty())
            });

        let env_java = env
            .java
            .as_deref()
            .map(JavaPreference::parse)
            .filter(|p| !p.is_auto());
        let global_java = JavaPreference::parse(&global.java.selection);
        let java_preference = env_java.unwrap_or(global_java);

        let prefer_keyring = !matches!(
            env.keyring_backend
                .as_deref()
                .map(|s| s.trim().to_ascii_lowercase())
                .as_deref(),
            Some("file" | "vault" | "disabled" | "off" | "0")
        );

        Self {
            language_setting,
            download_source: global.download_source,
            max_memory_mb,
            min_memory_mb,
            extra_jvm_args: global.extra_jvm_args.clone(),
            isolate_versions: global.isolate_versions,
            show_game_log: global.show_game_log,
            max_concurrent_downloads: global.max_concurrent_downloads.clamp(1, 64),
            connect_timeout_secs: global.connect_timeout_secs.clamp(1, 300),
            read_timeout_secs: global.read_timeout_secs.clamp(1, 600),
            download_retries: global.download_retries.clamp(1, 10),
            progress_slots: global.progress_slots.clamp(1, 10),
            window_width: global.window_width,
            window_height: global.window_height,
            fullscreen: global.fullscreen,
            msa_client_id,
            curseforge_api_key,
            java_preference,
            java_auto_download: global.java.auto_download,
            prefer_keyring,
        }
    }
}

/// Fully resolved launch configuration adhering strictly to:
/// `CLI > Env > Instance config > Global config.toml > Built-in defaults`.
#[derive(Debug, Clone)]
pub struct LaunchConfig {
    pub isolate: bool,
    pub game_dir: Option<PathBuf>,
    pub max_memory_mb: u32,
    pub min_memory_mb: u32,
    pub extra_jvm_args: Vec<String>,
    pub window_width: Option<u32>,
    pub window_height: Option<u32>,
    pub fullscreen: bool,
    pub fullscreen_width: Option<u32>,
    pub fullscreen_height: Option<u32>,
    pub graphics_backend: Option<String>,
    pub vulkan_validation: bool,
    pub render_debug_labels: bool,
    pub demo: bool,
    pub disable_multiplayer: bool,
    pub disable_chat: bool,
    pub jfr_profile: bool,
    pub proxy_host: Option<String>,
    pub proxy_port: Option<u16>,
    pub extra_game_args: Vec<String>,
    pub show_game_log: bool,
    pub java_preference: JavaPreference,
    pub java_auto_download: bool,
    pub native_libs: NativeLibsConfig,
    pub quick_play: QuickPlayConfig,
}

impl LaunchConfig {
    pub fn resolve(
        cli: &LaunchCliOverrides,
        env: &EnvOverrides,
        instance: &Instance,
        instance_cfg: Option<&InstanceOverrides>,
        global: &Config,
    ) -> Self {
        let inst_isolate = instance_cfg
            .and_then(|o| o.isolated)
            .unwrap_or(instance.isolated);
        let isolate = cli
            .isolate
            .unwrap_or(inst_isolate && global.isolate_versions);

        let max_memory_mb = cli
            .max_memory_mb
            .or(env.max_memory_mb)
            .or_else(|| instance_cfg.and_then(|o| o.max_memory_mb))
            .or(instance.max_memory_mb)
            .unwrap_or(global.max_memory_mb);

        let min_memory_mb = instance_cfg
            .and_then(|o| o.min_memory_mb)
            .unwrap_or(global.min_memory_mb)
            .min(max_memory_mb);

        let extra_jvm_args = instance_cfg
            .and_then(|o| o.extra_jvm_args.clone())
            .unwrap_or_else(|| global.extra_jvm_args.clone());

        let show_game_log = cli.show_game_log.unwrap_or(global.show_game_log);

        // Java preference chain: CLI > Env > Instance > Global > Auto
        let cli_java = cli.java.as_deref().map(JavaPreference::parse);
        let env_java = env
            .java
            .as_deref()
            .map(JavaPreference::parse)
            .filter(|p| !p.is_auto());
        let inst_java = instance_cfg
            .and_then(|o| o.java.clone())
            .filter(|p| !p.is_auto())
            .or_else(|| {
                instance
                    .java
                    .as_deref()
                    .map(JavaPreference::parse)
                    .filter(|p| !p.is_auto())
            })
            .or_else(|| instance.java_path.clone().map(JavaPreference::Path));
        let global_java = JavaPreference::parse(&global.java.selection);

        let java_preference = match cli_java {
            Some(pref) => pref,
            None => env_java
                .or(inst_java)
                .unwrap_or(global_java),
        };

        let java_auto_download = instance_cfg
            .and_then(|o| o.java_auto_download)
            .unwrap_or(global.java.auto_download);

        let native_libs = instance_cfg
            .map(|o| o.native_libs.resolve_with_global(&global.native_libs))
            .unwrap_or_else(|| global.native_libs.clone());
        let quick_play = instance_cfg
            .map(|o| o.quick_play.clone())
            .unwrap_or_default();

        let game_dir = instance_cfg.and_then(|o| o.game_dir.clone());

        Self {
            isolate,
            game_dir,
            max_memory_mb,
            min_memory_mb,
            extra_jvm_args,
            window_width: instance_cfg
                .and_then(|o| o.window_width)
                .or(global.window_width),
            window_height: instance_cfg
                .and_then(|o| o.window_height)
                .or(global.window_height),
            fullscreen: instance_cfg
                .and_then(|o| o.fullscreen)
                .unwrap_or(global.fullscreen),
            fullscreen_width: instance_cfg.and_then(|o| o.fullscreen_width),
            fullscreen_height: instance_cfg.and_then(|o| o.fullscreen_height),
            graphics_backend: instance_cfg.and_then(|o| o.graphics_backend.clone()),
            vulkan_validation: instance_cfg.and_then(|o| o.vulkan_validation).unwrap_or(false),
            render_debug_labels: instance_cfg.and_then(|o| o.render_debug_labels).unwrap_or(false),
            demo: instance_cfg.and_then(|o| o.demo).unwrap_or(false),
            disable_multiplayer: instance_cfg.and_then(|o| o.disable_multiplayer).unwrap_or(false),
            disable_chat: instance_cfg.and_then(|o| o.disable_chat).unwrap_or(false),
            jfr_profile: instance_cfg.and_then(|o| o.jfr_profile).unwrap_or(false),
            proxy_host: instance_cfg.and_then(|o| o.proxy_host.clone()),
            proxy_port: instance_cfg.and_then(|o| o.proxy_port),
            extra_game_args: instance_cfg
                .and_then(|o| o.extra_game_args.clone())
                .unwrap_or_default(),
            show_game_log,
            java_preference,
            java_auto_download,
            native_libs,
            quick_play,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::minecraft::{InstallState, LoaderKind};
    use chrono::Utc;

    fn dummy_instance() -> Instance {
        Instance {
            id: 1,
            name: "demo".into(),
            aliases: Vec::new(),
            state: InstallState::Ready,
            minecraft_version: "1.21.4".into(),
            loader: LoaderKind::Vanilla,
            loader_version: None,
            version_id: "1.21.4".into(),
            isolated: true,
            created_at: Utc::now(),
            last_played: None,
            java: Some("17".into()),
            java_path: None,
            max_memory_mb: Some(3072),
        }
    }

    #[test]
    fn enforces_cli_over_env_over_instance_over_global_priority() {
        let mut global = Config::default();
        global.max_memory_mb = 2048;
        global.java.selection = "8".into();

        let inst = dummy_instance();
        let inst_override = InstanceOverrides {
            java: Some(JavaPreference::Major(21)),
            max_memory_mb: Some(4096),
            ..Default::default()
        };

        // 1. Instance overrides global
        let cfg1 = LaunchConfig::resolve(
            &LaunchCliOverrides::default(),
            &EnvOverrides::default(),
            &inst,
            Some(&inst_override),
            &global,
        );
        assert_eq!(cfg1.max_memory_mb, 4096);
        assert_eq!(cfg1.java_preference, JavaPreference::Major(21));

        // 2. Env overrides instance
        let env = EnvOverrides {
            java: Some("17".into()),
            max_memory_mb: Some(6144),
            ..Default::default()
        };
        let cfg2 = LaunchConfig::resolve(
            &LaunchCliOverrides::default(),
            &env,
            &inst,
            Some(&inst_override),
            &global,
        );
        assert_eq!(cfg2.max_memory_mb, 6144);
        assert_eq!(cfg2.java_preference, JavaPreference::Major(17));

        // 3. CLI overrides env, instance, and global
        let cli = LaunchCliOverrides {
            java: Some("/custom/java".into()),
            max_memory_mb: Some(8192),
            isolate: Some(false),
            show_game_log: Some(true),
        };
        let cfg3 = LaunchConfig::resolve(&cli, &env, &inst, Some(&inst_override), &global);
        assert_eq!(cfg3.max_memory_mb, 8192);
        assert_eq!(
            cfg3.java_preference,
            JavaPreference::Path(PathBuf::from("/custom/java"))
        );
        assert!(!cfg3.isolate);
        assert!(cfg3.show_game_log);
    }
}

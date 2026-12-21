use std::collections::HashMap;
use std::path::PathBuf;

use crate::auth::Account;
use crate::config::{DownloadSource, LaunchConfig, StoragePaths};
use crate::download::MirrorConfig;
use crate::error::{Result, WmlError};
use crate::launch::native_libs::{
    apply_custom_lwjgl_classpath, resolve_native_libs, ResolvedNativeLibs,
};
use crate::minecraft::libraries::resolve_libraries;
use crate::minecraft::version::{ArgumentEntry, VersionMetadata};
use crate::minecraft::{Instance, RuleContext};

#[derive(Debug, Clone)]
pub struct LaunchPlan {
    pub jvm_args: Vec<String>,
    pub main_class: String,
    pub game_args: Vec<String>,
    pub working_dir: PathBuf,
    pub native_libs: ResolvedNativeLibs,
    pub replaced_lwjgl_jars: Vec<PathBuf>,
}

impl LaunchPlan {
    pub fn full_args(&self) -> Vec<String> {
        let mut all = Vec::with_capacity(self.jvm_args.len() + 1 + self.game_args.len());
        all.extend(self.jvm_args.iter().cloned());
        all.push(self.main_class.clone());
        all.extend(self.game_args.iter().cloned());
        all
    }
}

pub struct BuildLaunchOptions<'a> {
    pub instance: &'a Instance,
    pub version: &'a VersionMetadata,
    pub paths: &'a StoragePaths,
    pub launch_config: &'a LaunchConfig,
    pub account: &'a Account,
}

/// Builds the full cross-platform JVM + MainClass + Game arguments for any version
/// (from pre-1.6 Alpha/Beta and 1.7.10/1.12.2 up to latest 1.21+/NeoForge/Fabric/Forge).
///
/// Enforces verified authentication and game ownership before producing any launch plan.
pub fn build_launch_plan(opts: &BuildLaunchOptions<'_>) -> Result<LaunchPlan> {
    if !opts.account.ownership_verified
        || opts.account.access_token.trim().is_empty()
        || opts.account.access_token == "0"
        || opts.account.uuid.trim().is_empty()
    {
        return Err(WmlError::AuthenticationRequired);
    }

    let main_class = opts
        .version
        .main_class
        .clone()
        .ok_or_else(|| WmlError::Launch("version.json is missing `mainClass`".into()))?;

    let isolate = opts.launch_config.isolate;
    let game_dir = opts.launch_config.game_dir.clone().unwrap_or_else(|| {
        if isolate {
            opts.instance.instance_dir(opts.paths)
        } else {
            opts.paths.data_dir.clone()
        }
    });

    let qp = &opts.launch_config.quick_play;
    qp.validate()?;
    let qp_log = qp.qp_log_file.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let qp_world = qp.qp_world.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let qp_server = qp
        .qp_server_address
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let qp_realms = qp
        .qp_realms_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let supports_quick_play =
        version_supports_quick_play(opts.version, &opts.instance.minecraft_version);
    if !supports_quick_play && (qp_world.is_some() || qp_realms.is_some()) {
        return Err(WmlError::Config(format!(
            "Minecraft {} does not support Quick Play worlds or Realms (requires 1.20+; qpServerAddress works on pre-1.20 too).",
            opts.instance.minecraft_version
        )));
    }

    let resolved_native_libs = resolve_native_libs(&opts.launch_config.native_libs)?;

    let has_custom_res =
        opts.launch_config.window_width.is_some() && opts.launch_config.window_height.is_some();
    let rule_ctx = RuleContext::current()
        .with_feature("is_demo_user", opts.launch_config.demo)
        .with_feature("has_custom_resolution", has_custom_res)
        .with_feature("has_quick_plays_support", supports_quick_play && qp_log.is_some())
        .with_feature(
            "is_quick_play_singleplayer",
            supports_quick_play && qp_world.is_some(),
        )
        .with_feature(
            "is_quick_play_multiplayer",
            supports_quick_play && qp_server.is_some(),
        )
        .with_feature(
            "is_quick_play_realms",
            supports_quick_play && qp_realms.is_some(),
        );

    let mirror = MirrorConfig::new(DownloadSource::Official);
    let resolved_libs = resolve_libraries(
        opts.version,
        &opts.paths.libraries_dir(),
        &rule_ctx,
        &mirror,
    )?;

    // Build classpath with OS-native separator via std::env::join_paths, replacing `org.lwjgl:*`
    // JARs when custom/system LWJGL provides replacement JARs.
    let (mut cp_entries, replaced_lwjgl_jars) = apply_custom_lwjgl_classpath(
        resolved_libs.classpath_jars,
        &resolved_native_libs.custom_lwjgl_jars,
    );
    let client_jar = opts.instance.client_jar_path(opts.paths);
    if client_jar.is_file() && !cp_entries.contains(&client_jar) {
        cp_entries.push(client_jar);
    }

    // Keep Forge/NeoForge bootstraplauncher first when present.
    if let Some(pos) = cp_entries.iter().position(|p| {
        p.file_name()
            .map(|n| n.to_string_lossy().contains("bootstraplauncher"))
            .unwrap_or(false)
    }) {
        let entry = cp_entries.remove(pos);
        cp_entries.insert(0, entry);
    }

    let classpath = std::env::join_paths(&cp_entries)
        .map_err(|e| WmlError::Launch(format!("failed to join classpath: {e}")))?
        .to_string_lossy()
        .into_owned();

    let cp_sep = if cfg!(windows) { ";" } else { ":" };
    let natives_dir = opts.instance.natives_dir(opts.paths);
    let assets_dir = opts.paths.assets_dir();
    let asset_index_id = opts.version.effective_asset_index_id();
    let virtual_assets_dir = opts.paths.asset_virtual_dir().join(&asset_index_id);
    let legacy_assets = if virtual_assets_dir.is_dir() {
        virtual_assets_dir
    } else {
        assets_dir.clone()
    };

    let mut vars: HashMap<&str, String> = HashMap::new();
    vars.insert("auth_player_name", opts.account.username.clone());
    vars.insert("auth_uuid", opts.account.uuid.clone());
    vars.insert("auth_access_token", opts.account.access_token.clone());
    vars.insert("auth_session", opts.account.access_token.clone());
    vars.insert("user_type", opts.account.user_type_arg().to_string());
    vars.insert("user_properties", "{}".to_string());
    vars.insert("version_name", opts.version.id.clone());
    vars.insert(
        "version_type",
        opts.version
            .version_type
            .clone()
            .unwrap_or_else(|| "release".to_string()),
    );
    vars.insert("game_directory", game_dir.display().to_string());
    vars.insert("assets_root", assets_dir.display().to_string());
    vars.insert("game_assets", legacy_assets.display().to_string());
    vars.insert("assets_index_name", asset_index_id);
    vars.insert("natives_directory", natives_dir.display().to_string());
    vars.insert("launcher_name", "wml".to_string());
    vars.insert("launcher_version", env!("CARGO_PKG_VERSION").to_string());
    vars.insert("classpath", classpath);
    vars.insert(
        "library_directory",
        opts.paths.libraries_dir().display().to_string(),
    );
    vars.insert("classpath_separator", cp_sep.to_string());
    vars.insert("clientid", "0".to_string());
    vars.insert(
        "auth_xuid",
        opts.account.xuid.clone().unwrap_or_else(|| "0".to_string()),
    );
    if let Some(w) = opts.launch_config.window_width {
        vars.insert("resolution_width", w.to_string());
    }
    if let Some(h) = opts.launch_config.window_height {
        vars.insert("resolution_height", h.to_string());
    }
    if let Some(log_path) = qp_log {
        vars.insert("quickPlayPath", log_path.to_string());
    }
    if let Some(world) = qp_world {
        vars.insert("quickPlaySingleplayer", world.to_string());
    }
    if let Some(server) = qp_server {
        vars.insert("quickPlayMultiplayer", server.to_string());
    }
    if let Some(realms) = qp_realms {
        vars.insert("quickPlayRealms", realms.to_string());
    }

    // 1. JVM arguments
    let max_mem = opts.launch_config.max_memory_mb;
    let min_mem = opts.launch_config.min_memory_mb.min(max_mem);

    let mut jvm_args = vec![format!("-Xms{min_mem}m"), format!("-Xmx{max_mem}m")];

    // Log4j configuration argument if available on disk.
    if let Some(log_client) = opts
        .version
        .logging
        .as_ref()
        .and_then(|l| l.client.as_ref())
    {
        let log_cfg_path = opts.paths.asset_log_configs_dir().join(&log_client.file.id);
        if log_cfg_path.is_file() {
            let resolved = log_client
                .argument
                .replace("${path}", &log_cfg_path.display().to_string());
            jvm_args.push(resolved);
        }
    }

    // User extra JVM args
    jvm_args.extend(opts.launch_config.extra_jvm_args.iter().cloned());

    // System / Custom LWJGL & OpenAL native library JVM properties
    if let Some(lwjgl_dir) = &resolved_native_libs.lwjgl_library_path {
        jvm_args.push(format!("-Dorg.lwjgl.librarypath={}", lwjgl_dir.display()));
    }
    if let Some(openal_lib) = &resolved_native_libs.openal_lib_path {
        jvm_args.push(format!(
            "-Dorg.lwjgl.openal.libname={}",
            openal_lib.display()
        ));
    }

    let mut has_manifest_jvm_args = false;
    if let Some(args) = &opts.version.arguments {
        if !args.jvm.is_empty() {
            has_manifest_jvm_args = true;
            for raw in evaluate_entries(&args.jvm, &rule_ctx) {
                jvm_args.push(substitute_placeholders(&raw, &vars));
            }
        }
    }

    // Ensure `-Djava.library.path` and `-cp` are present for pre-1.13 or minimal loader JSONs.
    if !has_manifest_jvm_args {
        if cfg!(target_os = "macos") {
            jvm_args.push("-XstartOnFirstThread".to_string());
        }
        jvm_args.push(format!("-Djava.library.path={}", natives_dir.display()));
        jvm_args.push("-cp".to_string());
        jvm_args.push(vars.get("classpath").cloned().unwrap_or_default());
    } else if !jvm_args.iter().any(|a| a == "-cp" || a == "-classpath") {
        jvm_args.push("-cp".to_string());
        jvm_args.push(vars.get("classpath").cloned().unwrap_or_default());
    }

    // 2. Game arguments (modern 1.13+ OR legacy pre-1.13 `minecraftArguments`)
    let mut game_args = Vec::new();
    if let Some(args) = &opts.version.arguments {
        if !args.game.is_empty() {
            for raw in evaluate_entries(&args.game, &rule_ctx) {
                game_args.push(substitute_placeholders(&raw, &vars));
            }
        }
    }
    if game_args.is_empty() {
        if let Some(legacy_str) = &opts.version.minecraft_arguments {
            for token in legacy_str.split_whitespace() {
                game_args.push(substitute_placeholders(token, &vars));
            }
        }
    }

    if opts.launch_config.fullscreen && !game_args.iter().any(|a| a == "--fullscreen") {
        game_args.push("--fullscreen".to_string());
    }
    if let Some(fw) = opts.launch_config.fullscreen_width {
        if !game_args.iter().any(|a| a == "--fullscreenWidth") {
            game_args.push("--fullscreenWidth".to_string());
            game_args.push(fw.to_string());
        }
    }
    if let Some(fh) = opts.launch_config.fullscreen_height {
        if !game_args.iter().any(|a| a == "--fullscreenHeight") {
            game_args.push("--fullscreenHeight".to_string());
            game_args.push(fh.to_string());
        }
    }

    // Official Minecraft 26.4+ graphics backend & GPU debugging flags (verified from Main.class)
    if is_mc_version_at_least_26_4(&opts.instance.minecraft_version) {
        if let Some(backend) = opts
            .launch_config
            .graphics_backend
            .as_deref()
            .map(str::trim)
            .filter(|s| matches!(*s, "vulkan" | "opengl"))
        {
            if !game_args.iter().any(|a| a == "--graphicsBackend") {
                game_args.push("--graphicsBackend".to_string());
                game_args.push(backend.to_string());
            }
        }
        if opts.launch_config.vulkan_validation
            && !game_args.iter().any(|a| a == "--vulkanValidation")
        {
            game_args.push("--vulkanValidation".to_string());
        }
        if opts.launch_config.render_debug_labels
            && !game_args.iter().any(|a| a == "--renderDebugLabels")
        {
            game_args.push("--renderDebugLabels".to_string());
        }
    }

    // Official Minecraft client mode & networking flags
    if opts.launch_config.demo && !game_args.iter().any(|a| a == "--demo") {
        game_args.push("--demo".to_string());
    }
    if opts.launch_config.disable_multiplayer
        && !game_args.iter().any(|a| a == "--disableMultiplayer")
    {
        game_args.push("--disableMultiplayer".to_string());
    }
    if opts.launch_config.disable_chat && !game_args.iter().any(|a| a == "--disableChat") {
        game_args.push("--disableChat".to_string());
    }
    if opts.launch_config.jfr_profile && !game_args.iter().any(|a| a == "--jfrProfile") {
        game_args.push("--jfrProfile".to_string());
    }
    if let Some(host) = opts
        .launch_config
        .proxy_host
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if !game_args.iter().any(|a| a == "--proxyHost") {
            game_args.push("--proxyHost".to_string());
            game_args.push(host.to_string());
        }
        if let Some(port) = opts.launch_config.proxy_port {
            if port > 0 && !game_args.iter().any(|a| a == "--proxyPort") {
                game_args.push("--proxyPort".to_string());
                game_args.push(port.to_string());
            }
        }
    }

    // Quick Play fallback injection:
    // - On 1.20+, inject `--quickPlay*` if the loader's version.json omitted Mojang's conditional rules.
    // - On pre-1.20, map `qpServerAddress` to `--server <host> --port <port>`.
    if supports_quick_play {
        if let Some(log_path) = qp_log {
            if !game_args.iter().any(|a| a == "--quickPlayPath") {
                game_args.push("--quickPlayPath".to_string());
                game_args.push(log_path.to_string());
            }
        }
        if let Some(world) = qp_world {
            if !game_args.iter().any(|a| a == "--quickPlaySingleplayer") {
                game_args.push("--quickPlaySingleplayer".to_string());
                game_args.push(world.to_string());
            }
        }
        if let Some(server) = qp_server {
            if !game_args.iter().any(|a| a == "--quickPlayMultiplayer") {
                game_args.push("--quickPlayMultiplayer".to_string());
                game_args.push(server.to_string());
            }
        }
        if let Some(realms) = qp_realms {
            if !game_args.iter().any(|a| a == "--quickPlayRealms") {
                game_args.push("--quickPlayRealms".to_string());
                game_args.push(realms.to_string());
            }
        }
    } else if let Some(server) = qp_server {
        let (host, port) = parse_server_host_port(server);
        if !game_args.iter().any(|a| a == "--server") {
            game_args.push("--server".to_string());
            game_args.push(host);
            game_args.push("--port".to_string());
            game_args.push(port.to_string());
        }
    }

    // Append custom user extra game args last so user overrides take effect cleanly.
    for extra in &opts.launch_config.extra_game_args {
        if !extra.trim().is_empty() {
            game_args.push(extra.clone());
        }
    }

    Ok(LaunchPlan {
        jvm_args,
        main_class,
        game_args,
        working_dir: game_dir,
        native_libs: resolved_native_libs,
        replaced_lwjgl_jars,
    })
}

/// Checks whether a Minecraft version is 26.4+ (introduced official Vulkan / OpenGL backend selector).
pub fn is_mc_version_at_least_26_4(mc_version: &str) -> bool {
    let trimmed = mc_version.trim();
    let parts: Vec<&str> = trimmed.split('.').collect();
    if let Some(first) = parts.first().and_then(|s| s.parse::<u32>().ok()) {
        if first > 26 {
            return true;
        }
        if first == 26 {
            if let Some(minor) = parts
                .get(1)
                .and_then(|s| s.split('-').next())
                .and_then(|s| s.parse::<u32>().ok())
            {
                return minor >= 4;
            }
        }
    }
    false
}

/// Synchronizes Minecraft 26.4+ `preferredGraphicsBackend` in `<game_dir>/options.txt` atomically,
/// preserving all other user settings in `options.txt`.
pub fn apply_graphics_backend_to_options_txt(
    game_dir: &std::path::Path,
    backend: Option<&str>,
) -> Result<()> {
    let desired = match backend.map(str::trim) {
        Some(v) if v.eq_ignore_ascii_case("vulkan") => "vulkan",
        Some(v) if v.eq_ignore_ascii_case("opengl") => "opengl",
        _ => "default",
    };

    let options_path = game_dir.join("options.txt");
    if !options_path.is_file() {
        if desired == "default" {
            return Ok(());
        }
        if let Some(parent) = options_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| WmlError::io_path(parent, e))?;
        }
        return crate::config::atomic_write_str(
            &options_path,
            &format!("preferredGraphicsBackend:\"{desired}\"\n"),
        );
    }

    let raw = std::fs::read_to_string(&options_path)
        .map_err(|e| WmlError::io_path(&options_path, e))?;
    let line_ending = if raw.contains("\r\n") { "\r\n" } else { "\n" };
    let target_line = format!("preferredGraphicsBackend:\"{desired}\"");

    let mut found = false;
    let mut lines: Vec<String> = raw
        .lines()
        .map(|line| {
            if line.starts_with("preferredGraphicsBackend:") {
                found = true;
                target_line.clone()
            } else {
                line.to_string()
            }
        })
        .collect();

    if !found {
        if desired == "default" {
            return Ok(());
        }
        lines.push(target_line);
    }

    let mut out = lines.join(line_ending);
    if !out.is_empty() {
        out.push_str(line_ending);
    }
    crate::config::atomic_write_str(&options_path, &out)
}

/// Checks whether a version supports Minecraft 1.20+ Quick Play arguments.
pub fn version_supports_quick_play(version: &VersionMetadata, mc_version: &str) -> bool {
    if let Some(args) = &version.arguments {
        for entry in &args.game {
            if let ArgumentEntry::Conditional { rules, .. } = entry {
                for rule in rules {
                    if let Some(features) = &rule.features {
                        if features.keys().any(|k| k.contains("quick_play")) {
                            return true;
                        }
                    }
                }
            }
        }
    }
    is_mc_version_at_least_1_20(mc_version)
}

fn is_mc_version_at_least_1_20(mc_version: &str) -> bool {
    let trimmed = mc_version.trim();
    let parts: Vec<&str> = trimmed.split('.').collect();
    if let Some(first) = parts.first().and_then(|s| s.parse::<u32>().ok()) {
        if first >= 26 {
            return true;
        }
        if first > 1 {
            return true;
        }
        if first == 1 {
            if let Some(minor) = parts
                .get(1)
                .and_then(|s| s.split('-').next())
                .and_then(|s| s.parse::<u32>().ok())
            {
                return minor >= 20;
            }
        }
    }
    // Snapshot IDs like `23w14a`..`25w...` (>= 23w14a introduced Quick Play in 1.20)
    if let Some((yr_s, rest)) = trimmed.split_once('w') {
        if let Ok(yr) = yr_s.parse::<u32>() {
            if yr > 23 {
                return true;
            }
            if yr == 23 {
                let wk: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                if let Ok(w) = wk.parse::<u32>() {
                    return w >= 14;
                }
            }
        }
    }
    false
}

/// Splits `host[:port]` (including bracketed IPv6 `[::1]:25565`) for pre-1.20 `--server`/`--port`.
pub fn parse_server_host_port(addr: &str) -> (String, u16) {
    let trimmed = addr.trim();
    if let Some(rest) = trimmed.strip_prefix('[') {
        if let Some((host, after)) = rest.split_once(']') {
            if let Some(port_str) = after.strip_prefix(':') {
                if let Ok(port) = port_str.parse::<u16>() {
                    return (host.to_string(), port);
                }
            }
            return (host.to_string(), 25565);
        }
    }
    if let Some((host, port_str)) = trimmed.rsplit_once(':') {
        if !host.contains(':') {
            if let Ok(port) = port_str.parse::<u16>() {
                return (host.to_string(), port);
            }
        }
    }
    (trimmed.to_string(), 25565)
}

fn evaluate_entries(entries: &[ArgumentEntry], ctx: &RuleContext) -> Vec<String> {
    let mut out = Vec::new();
    for entry in entries {
        match entry {
            ArgumentEntry::Simple(s) => out.push(s.clone()),
            ArgumentEntry::Conditional { rules, value } => {
                if ctx.allows(Some(rules)) {
                    out.extend(value.as_slice_vec());
                }
            }
        }
    }
    out
}

fn substitute_placeholders(template: &str, vars: &HashMap<&str, String>) -> String {
    let mut result = template.to_string();
    for (k, v) in vars {
        let needle = format!("${{{k}}}");
        if result.contains(&needle) {
            result = result.replace(&needle, v);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{Config, EnvOverrides, LaunchCliOverrides};
    use crate::minecraft::{InstallState, LoaderKind};
    use chrono::Utc;

    fn verified_test_account(name: &str) -> Account {
        Account {
            username: name.into(),
            uuid: "069a79f444e94726a5befca90e38aaf5".into(),
            access_token: "eyJhbGciOiJSUzI1NiJ9.verified.token".into(),
            refresh_token: "M.R3_BAY.refresh".into(),
            expires_at: Utc::now() + chrono::Duration::hours(12),
            ownership_verified: true,
            xuid: Some("2535412345678901".into()),
        }
    }

    #[test]
    fn builds_legacy_pre_1_13_launch_plan() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = StoragePaths::resolve(Some(tmp.path())).expect("paths");
        let cfg = Config::default();
        let acc = verified_test_account("Steve");
        let inst = Instance {
            id: 1,
            name: "legacy-1.7.10".into(),
            aliases: Vec::new(),
            state: InstallState::Ready,
            minecraft_version: "1.7.10".into(),
            loader: LoaderKind::Vanilla,
            loader_version: None,
            version_id: "1.7.10".into(),
            isolated: true,
            created_at: Utc::now(),
            last_played: None,
            java: None,
            java_path: None,
            max_memory_mb: None,
        };
        let ver: VersionMetadata = serde_json::from_str(
            r#"{
                "id": "1.7.10",
                "mainClass": "net.minecraft.client.main.Main",
                "minecraftArguments": "--username ${auth_player_name} --version ${version_name} --gameDir ${game_directory} --assetsDir ${assets_root} --assetIndex ${assets_index_name} --uuid ${auth_uuid} --accessToken ${auth_access_token} --userProperties ${user_properties} --userType ${user_type}",
                "assets": "1.7.10",
                "libraries": []
            }"#,
        )
        .expect("ver");

        let launch_cfg = LaunchConfig::resolve(
            &LaunchCliOverrides {
                max_memory_mb: Some(1024),
                ..Default::default()
            },
            &EnvOverrides::default(),
            &inst,
            None,
            &cfg,
        );
        let plan = build_launch_plan(&BuildLaunchOptions {
            instance: &inst,
            version: &ver,
            paths: &paths,
            launch_config: &launch_cfg,
            account: &acc,
        })
        .expect("plan");

        assert_eq!(plan.main_class, "net.minecraft.client.main.Main");
        assert!(plan.jvm_args.contains(&"-Xmx1024m".to_string()));
        assert!(plan.jvm_args.contains(&"-cp".to_string()));
        assert!(plan.game_args.contains(&"Steve".to_string()));
        assert!(plan.game_args.contains(&"msa".to_string()));
        assert!(!plan.game_args.iter().any(|a| a.contains("${")));
    }

    #[test]
    fn builds_modern_1_21_launch_plan_with_neoforge_placeholders() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = StoragePaths::resolve(Some(tmp.path())).expect("paths");
        let cfg = Config::default();
        let acc = verified_test_account("Alex");
        let inst = Instance {
            id: 2,
            name: "nf-1.21.4".into(),
            aliases: vec!["nf".into()],
            state: InstallState::Ready,
            minecraft_version: "1.21.4".into(),
            loader: LoaderKind::NeoForge,
            loader_version: Some("21.4.120".into()),
            version_id: "neoforge-21.4.120".into(),
            isolated: true,
            created_at: Utc::now(),
            last_played: None,
            java: None,
            java_path: None,
            max_memory_mb: None,
        };
        let ver: VersionMetadata = serde_json::from_str(
            r#"{
                "id": "neoforge-21.4.120",
                "mainClass": "cpw.mods.bootstraplauncher.BootstrapLauncher",
                "arguments": {
                    "jvm": [
                        "-Djava.library.path=${natives_directory}",
                        "-DlibraryDirectory=${library_directory}",
                        "-cp",
                        "${classpath}"
                    ],
                    "game": [
                        "--username", "${auth_player_name}",
                        "--version", "${version_name}",
                        "--gameDir", "${game_directory}"
                    ]
                },
                "libraries": []
            }"#,
        )
        .expect("ver");

        let launch_cfg = LaunchConfig::resolve(
            &LaunchCliOverrides::default(),
            &EnvOverrides::default(),
            &inst,
            None,
            &cfg,
        );
        let plan = build_launch_plan(&BuildLaunchOptions {
            instance: &inst,
            version: &ver,
            paths: &paths,
            launch_config: &launch_cfg,
            account: &acc,
        })
        .expect("plan");

        assert_eq!(plan.main_class, "cpw.mods.bootstraplauncher.BootstrapLauncher");
        assert!(!plan.jvm_args.iter().any(|a| a.contains("${")));
        assert!(!plan.game_args.iter().any(|a| a.contains("${")));

        // Unverified account must always be rejected
        let mut unverified = acc;
        unverified.ownership_verified = false;
        let err = build_launch_plan(&BuildLaunchOptions {
            instance: &inst,
            version: &ver,
            paths: &paths,
            launch_config: &launch_cfg,
            account: &unverified,
        });
        assert!(matches!(err, Err(WmlError::AuthenticationRequired)));
    }

    #[test]
    fn injects_custom_lwjgl_openal_and_quick_play_1_20_and_pre_1_20() {
        use crate::config::{InstanceOverrides, QuickPlayConfig};
        use crate::launch::{InstanceNativeLibsConfig, NativeLibMode};

        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = StoragePaths::resolve(Some(tmp.path())).expect("paths");
        let cfg = Config::default();
        let acc = verified_test_account("Alex");

        let custom_lwjgl_dir = tmp.path().join("my-lwjgl");
        std::fs::create_dir_all(&custom_lwjgl_dir).unwrap();
        let custom_lwjgl_jar = custom_lwjgl_dir.join("lwjgl-3.3.6.jar");
        std::fs::write(&custom_lwjgl_jar, b"jar").unwrap();
        let custom_openal = tmp.path().join("libopenal.so.1");
        std::fs::write(&custom_openal, b"openal").unwrap();

        let inst_1_21 = Instance {
            id: 1,
            name: "modern".into(),
            aliases: Vec::new(),
            state: InstallState::Ready,
            minecraft_version: "1.21.4".into(),
            loader: LoaderKind::Vanilla,
            loader_version: None,
            version_id: "1.21.4".into(),
            isolated: true,
            created_at: Utc::now(),
            last_played: None,
            java: None,
            java_path: None,
            max_memory_mb: None,
        };
        let ver_1_21: VersionMetadata = serde_json::from_str(
            r#"{
                "id": "1.21.4",
                "mainClass": "net.minecraft.client.main.Main",
                "arguments": {
                    "jvm": ["-Djava.library.path=${natives_directory}", "-cp", "${classpath}"],
                    "game": [
                        "--username", "${auth_player_name}",
                        { "rules": [{ "action": "allow", "features": { "has_quick_plays_support": true } }], "value": ["--quickPlayPath", "${quickPlayPath}"] },
                        { "rules": [{ "action": "allow", "features": { "is_quick_play_singleplayer": true } }], "value": ["--quickPlaySingleplayer", "${quickPlaySingleplayer}"] },
                        { "rules": [{ "action": "allow", "features": { "is_quick_play_multiplayer": true } }], "value": ["--quickPlayMultiplayer", "${quickPlayMultiplayer}"] },
                        { "rules": [{ "action": "allow", "features": { "is_quick_play_realms": true } }], "value": ["--quickPlayRealms", "${quickPlayRealms}"] }
                    ]
                },
                "libraries": [
                    { "name": "org.lwjgl:lwjgl:3.3.3" }
                ]
            }"#,
        )
        .unwrap();

        let overrides = InstanceOverrides {
            native_libs: InstanceNativeLibsConfig {
                lwjgl: Some(NativeLibMode::Custom),
                lwjgl_path: Some(custom_lwjgl_dir.clone()),
                openal: Some(NativeLibMode::Custom),
                openal_path: Some(custom_openal.clone()),
            },
            quick_play: QuickPlayConfig {
                qp_log_file: Some("logs/qp.json".into()),
                qp_world: Some("SurvivalWorld".into()),
                qp_server_address: None,
                qp_realms_id: None,
            },
            ..Default::default()
        };
        let launch_cfg = LaunchConfig::resolve(
            &LaunchCliOverrides::default(),
            &EnvOverrides::default(),
            &inst_1_21,
            Some(&overrides),
            &cfg,
        );
        let plan = build_launch_plan(&BuildLaunchOptions {
            instance: &inst_1_21,
            version: &ver_1_21,
            paths: &paths,
            launch_config: &launch_cfg,
            account: &acc,
        })
        .expect("plan 1.21");

        assert!(plan
            .jvm_args
            .contains(&format!("-Dorg.lwjgl.librarypath={}", custom_lwjgl_dir.display())));
        assert!(plan
            .jvm_args
            .contains(&format!("-Dorg.lwjgl.openal.libname={}", custom_openal.display())));
        assert!(plan.replaced_lwjgl_jars.contains(&custom_lwjgl_jar));
        let cp_val = plan
            .jvm_args
            .windows(2)
            .find(|w| w[0] == "-cp")
            .map(|w| w[1].as_str())
            .unwrap();
        assert!(cp_val.contains("lwjgl-3.3.6.jar"));
        assert!(!cp_val.contains("lwjgl-3.3.3.jar"));

        // 1.20+ Quick Play arguments present
        assert!(plan.game_args.windows(2).any(|w| w == ["--quickPlayPath", "logs/qp.json"]));
        assert!(plan
            .game_args
            .windows(2)
            .any(|w| w == ["--quickPlaySingleplayer", "SurvivalWorld"]));

        // Pre-1.20 with qpServerAddress maps to --server / --port
        let inst_1_19 = Instance {
            minecraft_version: "1.19.4".into(),
            version_id: "1.19.4".into(),
            ..inst_1_21.clone()
        };
        let ver_1_19: VersionMetadata = serde_json::from_str(
            r#"{
                "id": "1.19.4",
                "mainClass": "net.minecraft.client.main.Main",
                "arguments": { "jvm": ["-cp", "${classpath}"], "game": ["--username", "${auth_player_name}"] },
                "libraries": []
            }"#,
        )
        .unwrap();
        let pre_server_ovr = InstanceOverrides {
            quick_play: QuickPlayConfig {
                qp_server_address: Some("play.hypixel.net:25565".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let pre_cfg = LaunchConfig::resolve(
            &LaunchCliOverrides::default(),
            &EnvOverrides::default(),
            &inst_1_19,
            Some(&pre_server_ovr),
            &cfg,
        );
        let pre_plan = build_launch_plan(&BuildLaunchOptions {
            instance: &inst_1_19,
            version: &ver_1_19,
            paths: &paths,
            launch_config: &pre_cfg,
            account: &acc,
        })
        .expect("pre 1.20 server plan");
        assert!(pre_plan
            .game_args
            .windows(2)
            .any(|w| w == ["--server", "play.hypixel.net"]));
        assert!(pre_plan
            .game_args
            .windows(2)
            .any(|w| w == ["--port", "25565"]));

        // Pre-1.20 with qpWorld must return clear error
        let pre_world_ovr = InstanceOverrides {
            quick_play: QuickPlayConfig {
                qp_world: Some("OldWorld".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let pre_world_cfg = LaunchConfig::resolve(
            &LaunchCliOverrides::default(),
            &EnvOverrides::default(),
            &inst_1_19,
            Some(&pre_world_ovr),
            &cfg,
        );
        assert!(build_launch_plan(&BuildLaunchOptions {
            instance: &inst_1_19,
            version: &ver_1_19,
            paths: &paths,
            launch_config: &pre_world_cfg,
            account: &acc,
        })
        .is_err());
    }

    #[test]
    fn emits_mc_26_4_graphics_backend_official_flags_and_syncs_options_txt() {
        use crate::config::InstanceOverrides;

        let tmp = tempfile::tempdir().expect("tempdir");
        let paths = StoragePaths::resolve(Some(tmp.path())).expect("paths");
        let cfg = Config::default();
        let acc = verified_test_account("Alex");

        let inst_26_4 = Instance {
            id: 1,
            name: "mc264".into(),
            aliases: Vec::new(),
            state: InstallState::Ready,
            minecraft_version: "26.4".into(),
            loader: LoaderKind::Vanilla,
            loader_version: None,
            version_id: "26.4".into(),
            isolated: true,
            created_at: Utc::now(),
            last_played: None,
            java: None,
            java_path: None,
            max_memory_mb: None,
        };
        let ver_26_4: VersionMetadata = serde_json::from_str(
            r#"{
                "id": "26.4",
                "mainClass": "net.minecraft.client.main.Main",
                "arguments": {
                    "jvm": ["-cp", "${classpath}"],
                    "game": ["--username", "${auth_player_name}"]
                },
                "libraries": []
            }"#,
        )
        .unwrap();

        let overrides = InstanceOverrides {
            graphics_backend: Some("opengl".into()),
            vulkan_validation: Some(true),
            render_debug_labels: Some(true),
            fullscreen: Some(true),
            fullscreen_width: Some(2560),
            fullscreen_height: Some(1440),
            demo: Some(true),
            disable_multiplayer: Some(true),
            disable_chat: Some(true),
            jfr_profile: Some(true),
            proxy_host: Some("127.0.0.1".into()),
            proxy_port: Some(1080),
            extra_game_args: Some(vec!["--customFlag".into(), "42".into()]),
            ..Default::default()
        };
        let launch_cfg = LaunchConfig::resolve(
            &LaunchCliOverrides::default(),
            &EnvOverrides::default(),
            &inst_26_4,
            Some(&overrides),
            &cfg,
        );
        let plan = build_launch_plan(&BuildLaunchOptions {
            instance: &inst_26_4,
            version: &ver_26_4,
            paths: &paths,
            launch_config: &launch_cfg,
            account: &acc,
        })
        .expect("plan 26.4");

        assert!(plan.game_args.windows(2).any(|w| w == ["--graphicsBackend", "opengl"]));
        assert!(plan.game_args.contains(&"--vulkanValidation".to_string()));
        assert!(plan.game_args.contains(&"--renderDebugLabels".to_string()));
        assert!(plan.game_args.windows(2).any(|w| w == ["--fullscreenWidth", "2560"]));
        assert!(plan.game_args.windows(2).any(|w| w == ["--fullscreenHeight", "1440"]));
        assert!(plan.game_args.contains(&"--demo".to_string()));
        assert!(plan.game_args.contains(&"--disableMultiplayer".to_string()));
        assert!(plan.game_args.contains(&"--disableChat".to_string()));
        assert!(plan.game_args.contains(&"--jfrProfile".to_string()));
        assert!(plan.game_args.windows(2).any(|w| w == ["--proxyHost", "127.0.0.1"]));
        assert!(plan.game_args.windows(2).any(|w| w == ["--proxyPort", "1080"]));
        assert!(plan.game_args.windows(2).any(|w| w == ["--customFlag", "42"]));

        // options.txt sync preserves existing lines and updates preferredGraphicsBackend
        let game_dir = tmp.path().join("mc264-game");
        std::fs::create_dir_all(&game_dir).unwrap();
        let opt_path = game_dir.join("options.txt");
        std::fs::write(&opt_path, "fov:0.0\npreferredGraphicsBackend:\"default\"\nmaxFps:120\n")
            .unwrap();
        apply_graphics_backend_to_options_txt(&game_dir, Some("vulkan")).unwrap();
        let after = std::fs::read_to_string(&opt_path).unwrap();
        assert!(after.contains("fov:0.0"));
        assert!(after.contains("preferredGraphicsBackend:\"vulkan\""));
        assert!(after.contains("maxFps:120"));
    }
}

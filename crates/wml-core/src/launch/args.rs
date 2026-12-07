use std::collections::HashMap;
use std::path::PathBuf;

use crate::auth::Account;
use crate::config::{DownloadSource, LaunchConfig, StoragePaths};
use crate::download::MirrorConfig;
use crate::error::{Result, WmlError};
use crate::minecraft::libraries::resolve_libraries;
use crate::minecraft::version::{ArgumentEntry, VersionMetadata};
use crate::minecraft::{Instance, RuleContext};

#[derive(Debug, Clone)]
pub struct LaunchPlan {
    pub jvm_args: Vec<String>,
    pub main_class: String,
    pub game_args: Vec<String>,
    pub working_dir: PathBuf,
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
    let game_dir = if isolate {
        opts.instance.instance_dir(opts.paths)
    } else {
        opts.paths.data_dir.clone()
    };

    let has_custom_res =
        opts.launch_config.window_width.is_some() && opts.launch_config.window_height.is_some();
    let rule_ctx = RuleContext::current()
        .with_feature("is_demo_user", false)
        .with_feature("has_custom_resolution", has_custom_res)
        .with_feature("has_quick_plays_support", false);

    let mirror = MirrorConfig::new(DownloadSource::Official);
    let resolved_libs = resolve_libraries(
        opts.version,
        &opts.paths.libraries_dir(),
        &rule_ctx,
        &mirror,
    )?;

    // Build classpath with OS-native separator via std::env::join_paths.
    let mut cp_entries: Vec<PathBuf> = resolved_libs.classpath_jars;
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

    Ok(LaunchPlan {
        jvm_args,
        main_class,
        game_args,
        working_dir: game_dir,
    })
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
}

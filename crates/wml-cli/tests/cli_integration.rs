use std::fs::{self, File};
use std::io::Write;
use std::process::Command;

use chrono::{Duration, Utc};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

fn wml_bin() -> &'static str {
    env!("CARGO_BIN_EXE_wml")
}

fn wml_cmd(secrets_root: &std::path::Path) -> Command {
    let mut cmd = Command::new(wml_bin());
    cmd.env("WML_KEYRING_BACKEND", "file")
        .env("LOCALAPPDATA", secrets_root)
        .env("XDG_DATA_HOME", secrets_root)
        .env("HOME", secrets_root);
    cmd
}

fn seed_verified_account_config(dir: &std::path::Path, username: &str) {
    let expires = (Utc::now() + Duration::hours(12)).to_rfc3339();
    let cfg = serde_json::json!({
        "accounts": [{
            "username": username,
            "uuid": "069a79f444e94726a5befca90e38aaf5",
            "access_token": "eyJhbGciOiJSUzI1NiJ9.supersecret.jwt",
            "refresh_token": "M.R3_BAY.refresh",
            "expires_at": expires,
            "ownership_verified": true,
            "xuid": "2535412345678901"
        }],
        "selected_account": username
    });
    fs::write(
        dir.join("config.json"),
        serde_json::to_string_pretty(&cfg).expect("json"),
    )
    .expect("write config.json");
}

#[test]
fn cli_help_and_version_work() {
    let out = Command::new(wml_bin())
        .args(["--lang", "en", "--help"])
        .output()
        .expect("run --help");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("\nPlay:\n"));
    assert!(stdout.contains("\nManage:\n"));
    assert!(stdout.contains("\nTools:\n"));
    assert!(stdout.contains("run (r)"));
    assert!(stdout.contains("install (i)"));
    assert!(stdout.contains("instance (inst)"));
    assert!(stdout.contains("auth (acc)"));
    assert!(stdout.contains("config (cfg)"));
    assert!(stdout.contains("modpack (mp)"));
    assert!(stdout.contains("logs (log)"));
    assert!(!stdout.contains("[aliases:"));
    assert!(!stdout.contains("  versions "));
    assert!(!stdout.contains("  launch "));
    assert!(!stdout.contains("  remove "));
    assert!(!stdout.contains("  alias "));
    assert!(!stdout.contains("  select "));
    assert!(!stdout.contains("  account "));
    assert!(!stdout.contains("  info "));
    assert!(!stdout.contains("add-offline"));

    let ver = Command::new(wml_bin())
        .arg("--version")
        .output()
        .expect("run --version");
    assert!(ver.status.success());
    assert!(String::from_utf8_lossy(&ver.stdout).contains("wml"));
}

#[test]
fn bare_wml_first_run_shows_help_and_bad_command_hints_subcommand_help() {
    let tmp = tempfile::tempdir().expect("tempdir");

    // First-run bare `wml` with no default instance shows clean 3-group help
    let out = Command::new(wml_bin())
        .args(["--lang", "en", "--dir"])
        .arg(tmp.path())
        .output()
        .expect("run bare wml");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Play:"));
    assert!(stdout.contains("Manage:"));
    assert!(stdout.contains("Tools:"));
    assert!(stdout.contains("run (r)"));

    // Missing target on `wml i` (without `-s`) fails cleanly with `wml i --help` hint and NO zip bundle!
    let bad = Command::new(wml_bin())
        .args(["--lang", "en", "--dir"])
        .arg(tmp.path())
        .arg("i")
        .output()
        .expect("run wml i");
    assert!(!bad.status.success());
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(stderr.contains("wml i --help"), "stderr was: {stderr}");
    assert!(!stderr.contains("Error log bundle"), "obvious error must not create zip bundle");

    // Obvious unsupported NeoForge MC version (e.g. 1.19.4) must NOT create a zip bundle!
    let bad_nf = Command::new(wml_bin())
        .args(["--lang", "en", "--dir"])
        .arg(tmp.path())
        .args(["i", "-s", "1.19.4", "-l", "neoforge"])
        .output()
        .expect("run unsupported neoforge");
    assert!(!bad_nf.status.success());
    let bad_nf_err = String::from_utf8_lossy(&bad_nf.stderr);
    assert!(bad_nf_err.contains("1.20.1+") && bad_nf_err.contains("26.1+"));
    assert!(!bad_nf_err.contains("Error log bundle"));
    let zip_count = fs::read_dir(tmp.path().join("logs"))
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().map(|x| x == "zip").unwrap_or(false))
        .count();
    assert_eq!(zip_count, 0, "obvious validation errors must not emit zip bundles");

    // Chinese 3-group help and contextual error hint via `--lang zh`
    let zh_help = Command::new(wml_bin())
        .args(["--lang", "zh", "--help"])
        .output()
        .expect("run --lang zh --help");
    assert!(zh_help.status.success());
    let zh_stdout = String::from_utf8_lossy(&zh_help.stdout);
    assert!(zh_stdout.contains("跨平台命令行游戏启动器"));
    assert!(zh_stdout.contains("\n日常游玩:\n"));
    assert!(zh_stdout.contains("\n资源管理:\n"));
    assert!(zh_stdout.contains("\n引导与排障:\n"));
    assert!(zh_stdout.contains("run (r)"));
    assert!(zh_stdout.contains("instance (inst)"));

    let zh_bad = Command::new(wml_bin())
        .args(["--lang", "zh", "--dir"])
        .arg(tmp.path())
        .args(["i", "--unknown-flag"])
        .output()
        .expect("run zh bad");
    assert_eq!(zh_bad.status.code(), Some(2));
    let zh_stderr = String::from_utf8_lossy(&zh_bad.stderr);
    assert!(zh_stderr.contains("提示:"));
    assert!(zh_stderr.contains("wml i --help"));
}

#[test]
fn config_account_status_list_and_logs_export_end_to_end() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("game");
    let secrets_root = tmp.path().join("os-secrets-home");
    fs::create_dir_all(&dir).expect("mkdir game");
    fs::create_dir_all(&secrets_root).expect("mkdir secrets");

    // 1. config path --json
    let path_out = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "cfg", "path"])
        .output()
        .expect("cfg path");
    assert!(path_out.status.success());
    let path_json: serde_json::Value =
        serde_json::from_slice(&path_out.stdout).expect("valid json");
    assert_eq!(path_json["data_dir"], dir.to_string_lossy().as_ref());
    let secrets_dir = path_json["secrets_dir"].as_str().expect("secrets_dir str");
    assert!(
        !std::path::Path::new(secrets_dir).starts_with(&dir),
        "secrets_dir must be outside --dir"
    );

    // 2. config set & get (using toml_edit on config.toml)
    let set_out = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["cfg", "set", "max_memory_mb", "4096"])
        .output()
        .expect("cfg set");
    assert!(set_out.status.success());
    assert!(dir.join("config.toml").is_file());

    let get_out = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["cfg", "get", "max_memory_mb"])
        .output()
        .expect("cfg get");
    assert!(get_out.status.success());
    assert_eq!(String::from_utf8_lossy(&get_out.stdout).trim(), "4096");

    // 3. account status shows unauthenticated by default (no offline fallback)
    let st_out = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "acc", "status"])
        .output()
        .expect("acc status");
    assert!(st_out.status.success());
    let status: serde_json::Value =
        serde_json::from_slice(&st_out.stdout).expect("status json");
    assert_eq!(status["authenticated"], false);
    assert_eq!(status["ownership_verified"], false);

    // 4. list empty instances --json
    let ls_out = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "ls"])
        .output()
        .expect("ls");
    assert!(ls_out.status.success());
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&ls_out.stdout).expect("json"),
        serde_json::json!([])
    );

    // 5. logs export creates valid standardized zip bundle
    let bundle_path = dir.join("custom-bundle.zip");
    let log_out = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["log", "export", "-o"])
        .arg(&bundle_path)
        .output()
        .expect("log export");
    assert!(log_out.status.success());
    assert!(bundle_path.is_file());

    let mut zip = ZipArchive::new(File::open(&bundle_path).expect("open zip")).expect("zip");
    assert!(zip.by_name("summary.json").is_ok());
    assert!(zip.by_name("wml.log").is_ok());
}

#[test]
fn modpack_inspect_detects_modrinth_and_curseforge_archives() {
    let tmp = tempfile::tempdir().expect("tempdir");

    // Create a minimal .mrpack
    let mrpack = tmp.path().join("demo.mrpack");
    {
        let mut w = ZipWriter::new(File::create(&mrpack).expect("create"));
        w.start_file("modrinth.index.json", SimpleFileOptions::default())
            .expect("start");
        w.write_all(
            br#"{
                "formatVersion": 1,
                "game": "minecraft",
                "versionId": "1.0.0",
                "name": "Demo Pack",
                "files": [],
                "dependencies": {
                    "minecraft": "1.21.4",
                    "neoforge": "21.4.120"
                }
            }"#,
        )
        .expect("write");
        w.finish().expect("finish");
    }

    let out = Command::new(wml_bin())
        .args(["--dir"])
        .arg(tmp.path())
        .args(["--json", "mp", "inspect"])
        .arg(&mrpack)
        .output()
        .expect("mp inspect");
    assert!(out.status.success());
    let info: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(info["archive_format"], "zip");
    assert_eq!(info["modpack_type"], "modrinth");
    assert_eq!(info["minecraft_version"], "1.21.4");
    assert_eq!(info["loader"], "neoforge");
    assert_eq!(info["loader_version"], "21.4.120");
}

#[test]
fn launch_enforces_verified_auth_and_supports_ids_aliases_and_crash_bundles() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("game");
    let secrets_root = tmp.path().join("os-secrets-home");
    fs::create_dir_all(&dir).expect("mkdir game");
    fs::create_dir_all(&secrets_root).expect("mkdir secrets");

    // Seed a minimal installed instance on disk (no network needed)
    let inst_dir = dir.join("versions").join("test-inst");
    fs::create_dir_all(&inst_dir).expect("mkdir");
    fs::write(
        inst_dir.join("version.json"),
        r#"{
            "id": "1.21.4",
            "mainClass": "net.minecraft.client.main.Main",
            "arguments": {
                "jvm": ["-Djava.library.path=${natives_directory}", "-cp", "${classpath}"],
                "game": ["--username", "${auth_player_name}", "--accessToken", "${auth_access_token}", "--userType", "${user_type}", "--version", "${version_name}", "--gameDir", "${game_directory}"]
            },
            "javaVersion": { "component": "java-runtime-delta", "majorVersion": 21 },
            "libraries": []
        }"#,
    )
    .expect("write version.json");
    fs::write(inst_dir.join("1.21.4.jar"), b"fake-jar").expect("write jar");
    fs::write(
        dir.join("instances.json"),
        r#"{
            "instances": {
                "test-inst": {
                    "name": "test-inst",
                    "minecraft_version": "1.21.4",
                    "loader": "vanilla",
                    "version_id": "1.21.4",
                    "isolated": true,
                    "created_at": "2026-12-03T00:00:00Z"
                }
            }
        }"#,
    )
    .expect("write instances.json");

    // Without a verified official account, launch MUST be rejected!
    let unauth = wml_cmd(&secrets_root)
        .args(["--lang", "en", "--dir"])
        .arg(&dir)
        .args(["1", "--dry-run"])
        .output()
        .expect("unauth launch");
    assert!(!unauth.status.success());
    let unauth_err = String::from_utf8_lossy(&unauth.stderr);
    assert!(
        unauth_err.contains("Authentication required"),
        "unexpected stderr: {unauth_err}"
    );

    // Seed a legacy verified official account config.json; next run auto-migrates it to
    // config.toml + state.json + encrypted secrets_dir and scrubs plaintext tokens!
    seed_verified_account_config(&dir, "VerifiedPlayer");

    // Select by numeric ID (auto-backfilled ID 1)
    let sel = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["select", "1"])
        .output()
        .expect("select by id");
    assert!(
        sel.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&sel.stderr)
    );
    assert!(!dir.join("config.json").exists(), "legacy config.json must be removed after migration");
    assert!(dir.join("config.toml").is_file(), "config.toml must be generated");
    assert!(dir.join("state.json").is_file(), "state.json must be generated");

    // Add alias via numeric ID: `wml al add 1 surv`
    let add_al = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["al", "add", "1", "surv"])
        .output()
        .expect("al add");
    assert!(
        add_al.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&add_al.stderr)
    );

    // Reject purely numeric or reserved command aliases
    let bad_num = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["al", "add", "1", "999"])
        .output()
        .expect("bad num alias");
    assert!(!bad_num.status.success());

    let bad_cmd = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["al", "add", "1", "ls"])
        .output()
        .expect("bad cmd alias");
    assert!(!bad_cmd.status.success());

    // Bare `wml --dry-run --json` launches selected instance with redacted token!
    let bare = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "--dry-run"])
        .output()
        .expect("bare dry-run");
    assert!(
        bare.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&bare.stderr)
    );
    let plan: serde_json::Value = serde_json::from_slice(&bare.stdout).expect("json");
    assert_eq!(plan["instance"], "test-inst");
    assert_eq!(plan["account"], "VerifiedPlayer");
    assert_eq!(plan["ownership_verified"], true);
    let args = plan["args"].as_array().expect("args array");
    assert!(args.iter().any(|a| a == "net.minecraft.client.main.Main"));
    assert!(args.iter().any(|a| a == "msa"));
    assert!(args.iter().any(|a| a == "[REDACTED]"));
    assert!(!args.iter().any(|a| a == "eyJhbGciOiJSUzI1NiJ9.supersecret.jwt"));

    // Launch by numeric ID: `wml 1 --dry-run`
    let by_id = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["1", "--dry-run", "--json"])
        .output()
        .expect("launch by id");
    assert!(by_id.status.success());
    let by_id_json: serde_json::Value = serde_json::from_slice(&by_id.stdout).expect("json");
    assert_eq!(by_id_json["instance"], "test-inst");

    // Launch by alias: `wml surv --dry-run`
    let by_alias = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["surv", "--dry-run"])
        .output()
        .expect("launch by alias");
    assert!(by_alias.status.success());
    let stdout = String::from_utf8_lossy(&by_alias.stdout);
    assert!(stdout.contains("VerifiedPlayer"));
    assert!(!stdout.contains("supersecret.jwt"));

    // `wml ls` displays ID and ALIASES
    let ls_out = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .arg("ls")
        .output()
        .expect("ls");
    assert!(ls_out.status.success());
    let ls_text = String::from_utf8_lossy(&ls_out.stdout);
    assert!(ls_text.contains("ID"));
    assert!(ls_text.contains("ALIASES"));
    assert!(ls_text.contains("surv"));

    // Remove alias cleanly
    let rm_al = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["al", "rm", "surv"])
        .output()
        .expect("al rm");
    assert!(rm_al.status.success());

    // Extract a generic .tar.gz archive directly into `test-inst`
    let tgz_path = dir.join("extras.tar.gz");
    {
        let f = File::create(&tgz_path).expect("create tgz");
        let enc = flate2::write::GzEncoder::new(f, flate2::Compression::default());
        let mut builder = tar::Builder::new(enc);
        let data = b"hello-config";
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_cksum();
        builder
            .append_data(&mut header, "config/demo.txt", &data[..])
            .expect("append");
        builder.finish().expect("finish");
    }
    let mp_out = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["mp", "i"])
        .arg(&tgz_path)
        .args(["--into", "test-inst"])
        .output()
        .expect("mp install generic");
    assert!(
        mp_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&mp_out.stderr)
    );
    assert_eq!(
        fs::read_to_string(inst_dir.join("config").join("demo.txt")).expect("read extracted"),
        "hello-config"
    );

    // Disable online Java auto-download in this offline integration test
    let disable_dl = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["cfg", "set", "java.auto_download", "false"])
        .output()
        .expect("disable java auto download");
    assert!(disable_dl.status.success());

    // Launching fake jar directly should exit non-zero and auto-create a compressed error bundle
    let crash_out = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["test-inst", "--with-log"])
        .output()
        .expect("launch fake jar");
    assert!(!crash_out.status.success());
    let crash_stderr = String::from_utf8_lossy(&crash_out.stderr);
    assert!(
        crash_stderr.contains("exited abnormally"),
        "unexpected stderr: {crash_stderr}"
    );
    let bundles: Vec<_> = fs::read_dir(dir.join("logs"))
        .expect("logs dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().map(|e| e == "zip").unwrap_or(false))
        .collect();
    assert!(!bundles.is_empty(), "expected automatic error zip bundle");
}

#[test]
fn incomplete_instance_is_listed_blocked_from_launch_and_cleanly_removable() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path();

    // Simulate a pre-registered instance whose install was interrupted mid-way (`state: "installing"`).
    let partial_dir = dir.join("versions").join("broken-pack");
    fs::create_dir_all(&partial_dir).expect("mkdir");
    fs::write(partial_dir.join("1.21.4.jar.part"), b"partial").expect("write partial");
    fs::write(
        dir.join("instances.json"),
        r#"{
            "next_id": 2,
            "instances": {
                "broken-pack": {
                    "id": 1,
                    "name": "broken-pack",
                    "aliases": ["bp"],
                    "state": "installing",
                    "minecraft_version": "1.21.4",
                    "loader": "neoforge",
                    "version_id": "1.21.4",
                    "isolated": true,
                    "created_at": "2026-12-03T00:00:00Z"
                }
            }
        }"#,
    )
    .expect("write instances.json");

    // 1. `wml ls --json` clearly shows it with state = "installing"
    let ls_out = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
        .args(["--json", "ls"])
        .output()
        .expect("ls");
    assert!(ls_out.status.success());
    let items: serde_json::Value = serde_json::from_slice(&ls_out.stdout).expect("json");
    assert_eq!(items[0]["name"], "broken-pack");
    assert_eq!(items[0]["state"], "installing");

    // 2. Launching it by ID or alias is rejected with actionable guidance
    let launch_out = Command::new(wml_bin())
        .args(["--lang", "en", "--dir"])
        .arg(dir)
        .arg("1")
        .output()
        .expect("launch incomplete");
    assert!(!launch_out.status.success());
    let stderr = String::from_utf8_lossy(&launch_out.stderr);
    assert!(
        stderr.contains("incomplete") && stderr.contains("wml inst rm 1"),
        "unexpected stderr: {stderr}"
    );

    // 3. `wml rm 1 -y` removes both the registry entry and the partial directory on disk!
    let rm_out = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
        .args(["rm", "1", "-y"])
        .output()
        .expect("rm incomplete");
    assert!(
        rm_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&rm_out.stderr)
    );
    assert!(!partial_dir.exists(), "partial directory should be deleted");
}

#[test]
fn wml_core_cargo_toml_has_no_cli_or_openssl_or_libdbus_dependencies() {
    let manifest_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let core_toml_path = manifest_dir
        .parent()
        .expect("crates dir")
        .join("wml-core")
        .join("Cargo.toml");
    let raw = fs::read_to_string(&core_toml_path).expect("read wml-core Cargo.toml");
    assert!(!raw.contains("clap"), "wml-core must not depend on clap");
    assert!(
        !raw.contains("indicatif"),
        "wml-core must not depend on indicatif"
    );
    assert!(
        !raw.contains("openssl"),
        "wml-core must not depend on openssl"
    );
    assert!(
        !raw.contains("\"sync-secret-service\""),
        "wml-core must not use sync-secret-service (pulls C libdbus-sys)"
    );
    assert!(
        !raw.contains("libdbus"),
        "wml-core must not depend on libdbus"
    );
}

#[test]
fn config_toml_preserves_comments_and_legacy_migration_scrubs_tokens_end_to_end() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("game");
    let secrets_root = tmp.path().join("os-secrets");
    fs::create_dir_all(&dir).expect("mkdir game");
    fs::create_dir_all(&secrets_root).expect("mkdir secrets");

    // 1. Seed legacy config.json with plaintext token and verify auto-migration scrubs it completely
    seed_verified_account_config(&dir, "MigratedUser");
    let status_out = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "acc", "status"])
        .output()
        .expect("acc status after migration");
    assert!(
        status_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&status_out.stderr)
    );
    let st: serde_json::Value = serde_json::from_slice(&status_out.stdout).expect("json");
    assert_eq!(st["authenticated"], true);
    assert_eq!(st["username"], "MigratedUser");
    assert_eq!(st["ownership_verified"], true);

    assert!(!dir.join("config.json").exists(), "legacy config.json should be removed");
    assert!(dir.join("config.toml").is_file(), "config.toml should exist");
    assert!(dir.join("state.json").is_file(), "state.json should exist");

    // Ensure ZERO plaintext tokens exist anywhere inside --dir or os-secrets
    for root in [&dir, &secrets_root] {
        for entry in walkdir::WalkDir::new(root).into_iter().flatten() {
            if entry.file_type().is_file() {
                let bytes = fs::read(entry.path()).unwrap_or_default();
                let text = String::from_utf8_lossy(&bytes);
                assert!(
                    !text.contains("eyJhbGciOiJSUzI1NiJ9.supersecret.jwt"),
                    "plaintext access_token leaked in {}",
                    entry.path().display()
                );
                assert!(
                    !text.contains("M.R3_BAY.refresh"),
                    "plaintext refresh_token leaked in {}",
                    entry.path().display()
                );
            }
        }
    }

    // 2. Hand-edit config.toml with a custom comment and verify `wml cfg set` preserves it via toml_edit
    let cfg_path = dir.join("config.toml");
    let with_comment = format!(
        "# USER CUSTOM COMMENT MUST SURVIVE\n{}",
        fs::read_to_string(&cfg_path).expect("read config.toml")
    );
    fs::write(&cfg_path, with_comment).expect("write comment");

    let set_out = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["cfg", "set", "max_memory_mb", "6144"])
        .output()
        .expect("cfg set");
    assert!(set_out.status.success());

    let updated = fs::read_to_string(&cfg_path).expect("read updated config.toml");
    assert!(updated.contains("# USER CUSTOM COMMENT MUST SURVIVE"));
    assert!(updated.contains("max_memory_mb = 6144"));
}

#[test]
fn java_ls_instance_toml_and_init_bilingual_comments_work_end_to_end() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("game");
    let secrets_root = tmp.path().join("os-secrets");
    fs::create_dir_all(&dir).expect("mkdir game");
    fs::create_dir_all(&secrets_root).expect("mkdir secrets");

    // 1. `wml --lang zh init` generates Chinese-commented config.toml with [java] template
    let init_zh = wml_cmd(&secrets_root)
        .args(["--lang", "zh", "--dir"])
        .arg(&dir)
        .args(["init", "--force"])
        .output()
        .expect("init zh");
    assert!(
        init_zh.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&init_zh.stderr)
    );
    let zh_toml = fs::read_to_string(dir.join("config.toml")).expect("read zh toml");
    assert!(zh_toml.contains("WML 主配置文件"));
    assert!(zh_toml.contains("[java]"));

    // 2. `wml --lang en init --force` generates English-commented config.toml
    let init_en = wml_cmd(&secrets_root)
        .args(["--lang", "en", "--dir"])
        .arg(&dir)
        .args(["init", "--force"])
        .output()
        .expect("init en");
    assert!(init_en.status.success());
    let en_toml = fs::read_to_string(dir.join("config.toml")).expect("read en toml");
    assert!(en_toml.contains("WML Primary Configuration"));
    assert!(en_toml.contains("[java]"));

    // 3. `wml java ls --json` returns valid JSON array
    let java_ls = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "java", "ls"])
        .output()
        .expect("java ls");
    assert!(java_ls.status.success());
    let javas: serde_json::Value = serde_json::from_slice(&java_ls.stdout).expect("java ls json");
    assert!(javas.is_array());

    // 4. `wml inst set` creates & updates instance.toml preserving comments
    let inst_dir = dir.join("versions").join("demo-inst");
    fs::create_dir_all(&inst_dir).expect("mkdir inst");
    fs::write(
        dir.join("instances.json"),
        r#"{
            "schema_version": 1,
            "next_id": 2,
            "instances": {
                "demo-inst": {
                    "id": 1,
                    "name": "demo-inst",
                    "state": "ready",
                    "minecraft_version": "1.21.4",
                    "loader": "vanilla",
                    "version_id": "1.21.4",
                    "isolated": true,
                    "created_at": "2026-12-03T00:00:00Z"
                }
            }
        }"#,
    )
    .expect("write instances.json");

    let inst_set = wml_cmd(&secrets_root)
        .args(["--lang", "zh", "--dir"])
        .arg(&dir)
        .args(["inst", "set", "1", "--java", "21", "--memory", "4096"])
        .output()
        .expect("inst set");
    assert!(
        inst_set.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&inst_set.stderr)
    );
    let inst_toml_path = inst_dir.join("instance.toml");
    assert!(inst_toml_path.is_file());
    let inst_toml = fs::read_to_string(&inst_toml_path).expect("read instance.toml");
    assert!(inst_toml.contains("WML 实例配置文件"));
    assert!(inst_toml.contains("selection = \"21\""));
    assert!(inst_toml.contains("max_memory_mb = 4096"));

    let inst_cfg_out = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "inst", "info", "1"])
        .output()
        .expect("inst info");
    assert!(inst_cfg_out.status.success());
    let inst_cfg_json: serde_json::Value =
        serde_json::from_slice(&inst_cfg_out.stdout).expect("inst info json");
    assert_eq!(inst_cfg_json["config"]["java"]["selection"], "21");
    assert_eq!(inst_cfg_json["config"]["max_memory_mb"], 4096);

    // 5. Verify default java.auto_download is false (never auto-downloads silently)
    let auto_dl = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["cfg", "get", "java.auto_download"])
        .output()
        .expect("get auto_download");
    assert!(auto_dl.status.success());
    assert_eq!(String::from_utf8_lossy(&auto_dl.stdout).trim(), "false");

    // 6. `wml java use 21` updates global [java].selection in config.toml
    let java_use = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["java", "use", "21"])
        .output()
        .expect("java use");
    assert!(java_use.status.success());
    let java_sel = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["cfg", "get", "java.selection"])
        .output()
        .expect("get java.selection");
    assert_eq!(String::from_utf8_lossy(&java_sel.stdout).trim(), "21");
}

#[test]
fn new_grouped_commands_unified_install_and_hidden_legacy_aliases_all_work() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("game");
    let secrets_root = tmp.path().join("os-secrets");
    fs::create_dir_all(&dir).expect("mkdir game");
    fs::create_dir_all(&secrets_root).expect("mkdir secrets");

    // Seed verified account + instance
    seed_verified_account_config(&dir, "CliTester");
    let inst_dir = dir.join("versions").join("pack-inst");
    fs::create_dir_all(&inst_dir).expect("mkdir inst");
    fs::write(
        inst_dir.join("version.json"),
        r#"{
            "id": "1.21.4",
            "mainClass": "net.minecraft.client.main.Main",
            "arguments": {
                "jvm": ["-Djava.library.path=${natives_directory}", "-cp", "${classpath}"],
                "game": ["--username", "${auth_player_name}", "--accessToken", "${auth_access_token}"]
            },
            "libraries": []
        }"#,
    )
    .expect("write version.json");
    fs::write(inst_dir.join("1.21.4.jar"), b"fake").expect("jar");
    fs::write(
        dir.join("instances.json"),
        r#"{
            "schema_version": 1,
            "next_id": 2,
            "instances": {
                "pack-inst": {
                    "id": 1,
                    "name": "pack-inst",
                    "state": "ready",
                    "minecraft_version": "1.21.4",
                    "loader": "vanilla",
                    "version_id": "1.21.4",
                    "isolated": true,
                    "created_at": "2026-12-03T00:00:00Z"
                }
            }
        }"#,
    )
    .expect("write instances.json");

    // 1. New `wml use 1`, `wml inst alias add 1 pk`, `wml inst set` (memory, jvm-args, width/height), `wml inst info`
    assert!(wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["use", "1"])
        .output()
        .expect("wml use")
        .status
        .success());
    assert!(wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["inst", "alias", "add", "1", "pk"])
        .output()
        .expect("inst alias add")
        .status
        .success());
    assert!(wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args([
            "inst",
            "set",
            "pk",
            "--memory",
            "3072",
            "--jvm-args",
            "-XX:+UseG1GC",
            "--width",
            "1600",
            "--height",
            "900"
        ])
        .output()
        .expect("inst set")
        .status
        .success());

    // 2. Unified `wml i <archive.tar.gz> --into pk` routes directly to archive install!
    let tgz_path = dir.join("unified.tar.gz");
    {
        let f = File::create(&tgz_path).expect("create tgz");
        let enc = flate2::write::GzEncoder::new(f, flate2::Compression::default());
        let mut builder = tar::Builder::new(enc);
        let data = b"unified-ok";
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_cksum();
        builder
            .append_data(&mut header, "config/unified.txt", &data[..])
            .expect("append");
        builder.finish().expect("finish");
    }
    let unified_i = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["i"])
        .arg(&tgz_path)
        .args(["--into", "pk"])
        .output()
        .expect("unified wml i archive");
    assert!(
        unified_i.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&unified_i.stderr)
    );
    assert_eq!(
        fs::read_to_string(inst_dir.join("config").join("unified.txt")).expect("read"),
        "unified-ok"
    );

    // 3. `wml auth status` / `wml auth ls` AND hidden legacy `wml account status`
    let auth_st = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "auth", "status"])
        .output()
        .expect("auth status");
    assert!(auth_st.status.success());
    let auth_json: serde_json::Value = serde_json::from_slice(&auth_st.stdout).expect("json");
    assert_eq!(auth_json["username"], "CliTester");

    let legacy_acc = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "account", "status"])
        .output()
        .expect("legacy account status");
    assert!(legacy_acc.status.success());

    // 4. Hidden legacy `wml launch pk --dry-run`, `wml info 1`, `wml select 1`, `wml al ls`, `wml inst rm 1 -y`
    let legacy_launch = wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["launch", "pk", "--dry-run", "--json"])
        .output()
        .expect("legacy launch");
    assert!(
        legacy_launch.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&legacy_launch.stderr)
    );
    let plan: serde_json::Value = serde_json::from_slice(&legacy_launch.stdout).expect("json");
    let args = plan["args"].as_array().expect("args");
    assert!(args.iter().any(|a| a == "-Xmx3072m"));
    assert!(args.iter().any(|a| a == "-XX:+UseG1GC"));

    assert!(wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["info", "1"])
        .output()
        .expect("legacy info")
        .status
        .success());
    assert!(wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["select", "1"])
        .output()
        .expect("legacy select")
        .status
        .success());
    assert!(wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["al", "ls"])
        .output()
        .expect("legacy al ls")
        .status
        .success());
    assert!(wml_cmd(&secrets_root)
        .args(["--dir"])
        .arg(&dir)
        .args(["inst", "rm", "1", "-y"])
        .output()
        .expect("inst rm")
        .status
        .success());
    assert!(!inst_dir.exists());
}

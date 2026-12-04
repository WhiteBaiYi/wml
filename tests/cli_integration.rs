use std::fs::{self, File};
use std::io::Write;
use std::process::Command;

use chrono::{Duration, Utc};
use zip::write::SimpleFileOptions;
use zip::{ZipArchive, ZipWriter};

fn wml_bin() -> &'static str {
    env!("CARGO_BIN_EXE_wml")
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
    assert!(stdout.contains("launch (r,run,start)"));
    assert!(stdout.contains("install (i,add)"));
    assert!(!stdout.contains("[aliases:"));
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

    // First-run bare `wml` with no default instance shows clean help
    let out = Command::new(wml_bin())
        .args(["--lang", "en", "--dir"])
        .arg(tmp.path())
        .output()
        .expect("run bare wml");
    assert!(out.status.success());
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(stdout.contains("Commands:"));
    assert!(stdout.contains("launch (r,run,start)"));

    // Invalid subcommand usage (`wml i` without `<VERSION>`) hints `wml i --help`
    let bad = Command::new(wml_bin())
        .args(["--lang", "en", "--dir"])
        .arg(tmp.path())
        .arg("i")
        .output()
        .expect("run wml i");
    assert_eq!(bad.status.code(), Some(2));
    let stderr = String::from_utf8_lossy(&bad.stderr);
    assert!(stderr.contains("wml i --help"), "stderr was: {stderr}");

    // Chinese help and contextual error hint via `--lang zh`
    let zh_help = Command::new(wml_bin())
        .args(["--lang", "zh", "--help"])
        .output()
        .expect("run --lang zh --help");
    assert!(zh_help.status.success());
    let zh_stdout = String::from_utf8_lossy(&zh_help.stdout);
    assert!(zh_stdout.contains("跨平台命令行游戏启动器"));
    assert!(zh_stdout.contains("命令:"));
    assert!(zh_stdout.contains("launch (r,run,start)"));

    let zh_bad = Command::new(wml_bin())
        .args(["--lang", "zh", "--dir"])
        .arg(tmp.path())
        .arg("i")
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
    let dir = tmp.path();

    // 1. config path --json
    let path_out = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
        .args(["--json", "cfg", "path"])
        .output()
        .expect("cfg path");
    assert!(path_out.status.success());
    let path_json: serde_json::Value =
        serde_json::from_slice(&path_out.stdout).expect("valid json");
    assert_eq!(path_json["data_dir"], dir.to_string_lossy().as_ref());

    // 2. config set & get
    let set_out = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
        .args(["cfg", "set", "max_memory_mb", "4096"])
        .output()
        .expect("cfg set");
    assert!(set_out.status.success());

    let get_out = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
        .args(["cfg", "get", "max_memory_mb"])
        .output()
        .expect("cfg get");
    assert!(get_out.status.success());
    assert_eq!(String::from_utf8_lossy(&get_out.stdout).trim(), "4096");

    // 3. account status shows unauthenticated by default (no offline fallback)
    let st_out = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
        .args(["--json", "acc", "status"])
        .output()
        .expect("acc status");
    assert!(st_out.status.success());
    let status: serde_json::Value =
        serde_json::from_slice(&st_out.stdout).expect("status json");
    assert_eq!(status["authenticated"], false);
    assert_eq!(status["ownership_verified"], false);

    // 4. list empty instances --json
    let ls_out = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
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
    let log_out = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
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
    let dir = tmp.path();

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
    let unauth = Command::new(wml_bin())
        .args(["--lang", "en", "--dir"])
        .arg(dir)
        .args(["1", "--dry-run"])
        .output()
        .expect("unauth launch");
    assert!(!unauth.status.success());
    let unauth_err = String::from_utf8_lossy(&unauth.stderr);
    assert!(
        unauth_err.contains("Authentication required"),
        "unexpected stderr: {unauth_err}"
    );

    // Seed a verified official account for testing launch plan, IDs, aliases, and crash bundling
    seed_verified_account_config(dir, "VerifiedPlayer");

    // Select by numeric ID (auto-backfilled ID 1)
    let sel = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
        .args(["select", "1"])
        .output()
        .expect("select by id");
    assert!(
        sel.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&sel.stderr)
    );

    // Add alias via numeric ID: `wml al add 1 surv`
    let add_al = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
        .args(["al", "add", "1", "surv"])
        .output()
        .expect("al add");
    assert!(
        add_al.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&add_al.stderr)
    );

    // Reject purely numeric or reserved command aliases
    let bad_num = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
        .args(["al", "add", "1", "999"])
        .output()
        .expect("bad num alias");
    assert!(!bad_num.status.success());

    let bad_cmd = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
        .args(["al", "add", "1", "ls"])
        .output()
        .expect("bad cmd alias");
    assert!(!bad_cmd.status.success());

    // Bare `wml --dry-run --json` launches selected instance with redacted token!
    let bare = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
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
    let by_id = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
        .args(["1", "--dry-run", "--json"])
        .output()
        .expect("launch by id");
    assert!(by_id.status.success());
    let by_id_json: serde_json::Value = serde_json::from_slice(&by_id.stdout).expect("json");
    assert_eq!(by_id_json["instance"], "test-inst");

    // Launch by alias: `wml surv --dry-run`
    let by_alias = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
        .args(["surv", "--dry-run"])
        .output()
        .expect("launch by alias");
    assert!(by_alias.status.success());
    let stdout = String::from_utf8_lossy(&by_alias.stdout);
    assert!(stdout.contains("VerifiedPlayer"));
    assert!(!stdout.contains("supersecret.jwt"));

    // `wml ls` displays ID and ALIASES
    let ls_out = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
        .arg("ls")
        .output()
        .expect("ls");
    assert!(ls_out.status.success());
    let ls_text = String::from_utf8_lossy(&ls_out.stdout);
    assert!(ls_text.contains("ID"));
    assert!(ls_text.contains("ALIASES"));
    assert!(ls_text.contains("surv"));

    // Remove alias cleanly
    let rm_al = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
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
    let mp_out = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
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

    // Launching fake jar directly should exit non-zero and auto-create a compressed error bundle
    let crash_out = Command::new(wml_bin())
        .args(["--dir"])
        .arg(dir)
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
        stderr.contains("incomplete") && stderr.contains("wml rm 1"),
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

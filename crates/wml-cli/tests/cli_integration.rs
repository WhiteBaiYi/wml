use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::Path;
use std::process::Command;

use chrono::{Duration, Utc};
use flate2::write::GzEncoder;
use flate2::Compression;
use wml_core::content::nbt::{write_nbt, NbtTag};
use wml_core::mods::{compute_file_sha512, ModMetaEntry, ModSource, ModsMetadata};
use zip::ZipArchive;

fn wml_bin() -> &'static str {
    env!("CARGO_BIN_EXE_wml")
}

fn wml_cmd(secrets_root: &Path) -> Command {
    let mut cmd = Command::new(wml_bin());
    cmd.env("WML_KEYRING_BACKEND", "file")
        .env("LOCALAPPDATA", secrets_root)
        .env("XDG_DATA_HOME", secrets_root)
        .env("HOME", secrets_root);
    cmd
}

fn seed_verified_account_legacy_config(dir: &Path, username: &str) {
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

fn seed_ready_instance(dir: &Path, id: u32, name: &str, loader: &str, loader_ver: Option<&str>) {
    let inst_dir = dir.join("versions").join(name);
    fs::create_dir_all(&inst_dir).expect("mkdir inst");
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
    fs::write(inst_dir.join("1.21.4.jar"), b"fake-client-jar").expect("write client jar");

    let instances_file = dir.join("instances.json");
    let mut reg: serde_json::Value = if instances_file.is_file() {
        serde_json::from_str(&fs::read_to_string(&instances_file).unwrap()).unwrap()
    } else {
        serde_json::json!({ "schema_version": 1, "instances": {} })
    };
    reg["instances"][name] = serde_json::json!({
        "id": id,
        "name": name,
        "state": "ready",
        "minecraft_version": "1.21.4",
        "loader": loader,
        "loader_version": loader_ver,
        "version_id": "1.21.4",
        "isolated": true,
        "created_at": "2026-12-07T00:00:00Z"
    });
    fs::write(&instances_file, serde_json::to_string_pretty(&reg).unwrap()).unwrap();
}

#[test]
fn streamlined_root_inst_and_run_help_match_v050_2x6_design() {
    // 1. English root help: 2 groups, 6 modules, NO Arguments / Launch Options, concise 1 screen
    let en = Command::new(wml_bin())
        .args(["--lang", "en", "-h"])
        .output()
        .expect("en -h");
    assert!(en.status.success());
    let en_out = String::from_utf8_lossy(&en.stdout);
    assert!(en_out.contains("\nGame:\n"));
    assert!(en_out.contains("\nLauncher:\n"));
    for module in ["inst (i)", "auth (a)", "cfg (c)", "java (j)", "log (lg)", "tools (t)"] {
        assert!(en_out.contains(module), "missing '{module}' in:\n{en_out}");
    }
    assert!(!en_out.contains("Arguments:"));
    assert!(!en_out.contains("Launch Options:"));
    assert!(!en_out.contains("modpack (mp)"));
    assert!(!en_out.contains("  install "));
    assert!(en_out.lines().count() <= 35, "root help too tall:\n{en_out}");

    // 2. Chinese root help
    let zh = Command::new(wml_bin())
        .args(["--lang", "zh", "-h"])
        .output()
        .expect("zh -h");
    assert!(zh.status.success());
    let zh_out = String::from_utf8_lossy(&zh.stdout);
    assert!(zh_out.contains("\n游戏管理:\n"));
    assert!(zh_out.contains("\n启动器管理:\n"));
    assert!(!zh_out.contains("启动选项:"));
    assert!(!zh_out.contains("参数:"));

    // 3. `wml i -h` grouped into Instance Actions & Instance Content
    let inst_en = Command::new(wml_bin())
        .args(["--lang", "en", "i", "-h"])
        .output()
        .expect("i -h");
    assert!(inst_en.status.success());
    let inst_out = String::from_utf8_lossy(&inst_en.stdout);
    assert!(inst_out.contains("Instance Actions:"));
    assert!(inst_out.contains("Instance Content"));
    for item in [
        "run (r)",
        "add (a)",
        "list (ls)",
        "info (in)",
        "use (u)",
        "set (s)",
        "update (up)",
        "remove (rm)",
        "search (q)",
        "alias (al)",
        "export (ex)",
        "mod (m)",
        "world (w)",
        "server (sv)",
        "resourcepack (rp)",
        "shader (sh)",
    ] {
        assert!(inst_out.contains(item), "missing '{item}' in wml i -h:\n{inst_out}");
    }

    // 4. `wml i r -h` retains full Launch Options
    let run_help = Command::new(wml_bin())
        .args(["--lang", "en", "i", "r", "-h"])
        .output()
        .expect("i r -h");
    assert!(run_help.status.success());
    let run_out = String::from_utf8_lossy(&run_help.stdout);
    assert!(run_out.contains("--java"));
    assert!(run_out.contains("--max-memory"));
    assert!(run_out.contains("--dry-run"));
    assert!(run_out.contains("--with-log"));

    // 5. Version flag prints current crate version
    let ver = Command::new(wml_bin()).arg("-V").output().expect("-V");
    assert!(ver.status.success());
    assert!(String::from_utf8_lossy(&ver.stdout).contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn tools_banner_doctor_cfg_java_and_log_shorthands_return_unified_core_response() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("game");
    let secrets = tmp.path().join("secrets");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir_all(&secrets).unwrap();

    // 1. `wml t b --json` (tools banner)
    let banner = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "t", "b"])
        .output()
        .expect("t b");
    assert!(banner.status.success(), "stderr: {}", String::from_utf8_lossy(&banner.stderr));
    let bj: serde_json::Value = serde_json::from_slice(&banner.stdout).expect("banner json");
    assert_eq!(bj["schema_version"], 1);
    assert_eq!(bj["module"], "tools");
    assert_eq!(bj["action"], "banner");
    assert_eq!(bj["ok"], true);
    assert_eq!(bj["data"]["version"], env!("CARGO_PKG_VERSION"));
    assert!(bj["data"]["ascii_art"].as_array().unwrap().len() >= 5);

    // 2. `wml t doc --json` (tools doctor)
    let doc = wml_cmd(&secrets)
        .env("WML_MSA_CLIENT_ID", "test-client-id")
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "t", "doc"])
        .output()
        .expect("t doc");
    assert!(doc.status.success());
    let dj: serde_json::Value = serde_json::from_slice(&doc.stdout).expect("doctor json");
    assert_eq!(dj["schema_version"], 1);
    assert_eq!(dj["module"], "tools");
    assert_eq!(dj["action"], "doctor");
    assert_eq!(dj["ok"], true);
    assert_eq!(dj["data"]["healthy"], true);
    assert_eq!(dj["data"]["checks"].as_array().unwrap().len(), 5);

    // 3. `wml c p --json`, `wml c s`, `wml c in`, `wml c ls`, `wml c i -f`, `wml c rm -y`
    let path_out = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "c", "p"])
        .output()
        .expect("c p");
    assert!(path_out.status.success());
    let pj: serde_json::Value = serde_json::from_slice(&path_out.stdout).expect("c p json");
    assert_eq!(pj["module"], "cfg");
    assert_eq!(pj["action"], "path");
    let secrets_dir = pj["data"]["secrets_dir"].as_str().unwrap();
    assert!(!Path::new(secrets_dir).starts_with(&dir));

    let init_out = wml_cmd(&secrets)
        .args(["--lang", "zh", "--dir"])
        .arg(&dir)
        .args(["--json", "c", "i", "-f"])
        .output()
        .expect("c i -f");
    assert!(init_out.status.success());
    assert!(fs::read_to_string(dir.join("config.toml"))
        .unwrap()
        .contains("WML 主配置文件"));

    let set_out = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "c", "s", "max_memory_mb", "6144"])
        .output()
        .expect("c s");
    assert!(set_out.status.success());
    let sj: serde_json::Value = serde_json::from_slice(&set_out.stdout).unwrap();
    assert_eq!(sj["data"]["value"], "6144");
    // Comments preserved by toml_edit
    assert!(fs::read_to_string(dir.join("config.toml"))
        .unwrap()
        .contains("WML 主配置文件"));

    let info_out = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "c", "in", "max_memory_mb"])
        .output()
        .expect("c in");
    assert!(info_out.status.success());
    let ij: serde_json::Value = serde_json::from_slice(&info_out.stdout).unwrap();
    assert_eq!(ij["data"]["value"], "6144");

    let reset_out = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "c", "rm", "-y"])
        .output()
        .expect("c rm");
    assert!(reset_out.status.success());

    // 4. `wml j ls --json` & `wml j u 21 --json`
    let jls = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "j", "ls"])
        .output()
        .expect("j ls");
    assert!(jls.status.success());
    let jj: serde_json::Value = serde_json::from_slice(&jls.stdout).unwrap();
    assert_eq!(jj["module"], "java");
    assert_eq!(jj["action"], "list");
    assert_eq!(jj["data"]["auto_download"], false);

    let juse = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "j", "u", "21"])
        .output()
        .expect("j u");
    assert!(juse.status.success());
    let juj: serde_json::Value = serde_json::from_slice(&juse.stdout).unwrap();
    assert_eq!(juj["data"]["selection"], "21");

    // 5. `wml lg ls`, `wml lg ex`, `wml lg cl`
    let bundle = dir.join("diag.zip");
    let lex = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "lg", "ex", "-o"])
        .arg(&bundle)
        .output()
        .expect("lg ex");
    assert!(lex.status.success());
    assert!(bundle.is_file());
    let mut zip = ZipArchive::new(File::open(&bundle).unwrap()).unwrap();
    assert!(zip.by_name("summary.json").is_ok());
    assert!(zip.by_name("wml.log").is_ok());

    let lcl = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "lg", "cl", "--keep", "5"])
        .output()
        .expect("lg cl");
    assert!(lcl.status.success());

    // 6. Unauthenticated `wml a in --json` emits structured CoreError
    let ainfo = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "a", "in"])
        .output()
        .expect("a in");
    assert!(!ainfo.status.success());
    let err_json: serde_json::Value = serde_json::from_slice(&ainfo.stderr).expect("CoreError json");
    assert_eq!(err_json["schema_version"], 1);
    assert_eq!(err_json["ok"], false);
    assert_eq!(err_json["code"], "AUTH_REQUIRED");
}

#[test]
fn inst_lifecycle_aliases_launch_content_and_mrpack_export_work_end_to_end() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("game");
    let secrets = tmp.path().join("secrets");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir_all(&secrets).unwrap();

    seed_verified_account_legacy_config(&dir, "Alex");
    seed_ready_instance(&dir, 1, "fabric-main", "fabric", Some("0.16.10"));

    // Select via `wml i u 1` (also triggers legacy config.json migration & scrubbing)
    let use_out = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "i", "u", "1"])
        .output()
        .expect("i u 1");
    assert!(use_out.status.success(), "stderr: {}", String::from_utf8_lossy(&use_out.stderr));
    assert!(!dir.join("config.json").exists());
    assert!(dir.join("config.toml").is_file());

    // Ensure ZERO plaintext tokens exist anywhere on disk
    for root in [&dir, &secrets] {
        for entry in walkdir::WalkDir::new(root).into_iter().flatten() {
            if entry.file_type().is_file() {
                let raw = fs::read(entry.path()).unwrap_or_default();
                let text = String::from_utf8_lossy(&raw);
                assert!(!text.contains("eyJhbGciOiJSUzI1NiJ9.supersecret.jwt"));
                assert!(!text.contains("M.R3_BAY.refresh"));
            }
        }
    }

    // Aliases: add, list, reject reserved v0.5.0 module/shorthand/target names
    let al_add = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "i", "al", "a", "1", "fm"])
        .output()
        .expect("i al a");
    assert!(al_add.status.success());

    for reserved in ["inst", "i", "auth", "a", "cfg", "c", "java", "j", "log", "lg", "tools", "t", "default", "latest", "123"] {
        let bad = wml_cmd(&secrets)
            .args(["--dir"])
            .arg(&dir)
            .args(["i", "al", "a", "1", reserved])
            .output()
            .expect("bad alias");
        assert!(!bad.status.success(), "reserved alias '{reserved}' should be rejected");
    }

    // Edit instance config via `wml i s` (Java, memory, Quick Play)
    let set_out = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args([
            "--json",
            "i",
            "s",
            "default",
            "--java",
            "21",
            "--max-memory",
            "4096",
            "--qp-server",
            "mc.example.com:25565",
        ])
        .output()
        .expect("i s");
    assert!(set_out.status.success(), "stderr: {}", String::from_utf8_lossy(&set_out.stderr));
    let inst_toml_raw =
        fs::read_to_string(dir.join("versions").join("fabric-main").join("instance.toml")).unwrap();
    assert!(inst_toml_raw.contains("selection = \"21\""));
    assert!(inst_toml_raw.contains("max_memory_mb = 4096"));
    assert!(inst_toml_raw.contains("qpServerAddress = \"mc.example.com:25565\""));

    // Reset Java to `auto` so `--dry-run` works with whatever system Java is installed
    assert!(wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["i", "s", "default", "--java", "auto"])
        .output()
        .unwrap()
        .status
        .success());

    // Bare launch shortcut (`wml --dry-run --json`, `wml fm --dry-run --json`, `wml latest --dry-run --json`)
    for args in [
        vec!["--json", "--dry-run"],
        vec!["--json", "fm", "--dry-run"],
        vec!["--json", "latest", "--dry-run"],
        vec!["--json", "i", "r", "1", "--dry-run"],
    ] {
        let out = wml_cmd(&secrets)
            .args(["--dir"])
            .arg(&dir)
            .args(&args)
            .output()
            .expect("dry-run");
        assert!(
            out.status.success(),
            "args {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        let j: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(j["module"], "inst");
        assert_eq!(j["action"], "run");
        assert_eq!(j["data"]["instance"], "fabric-main");
        assert_eq!(j["data"]["dry_run"], true);
        let cmd_args = j["data"]["command_args"].as_array().unwrap();
        assert!(cmd_args.iter().any(|a| a == "--quickPlayMultiplayer"));
        assert!(!cmd_args.iter().any(|a| a == "eyJhbGciOiJSUzI1NiJ9.supersecret.jwt"));
    }

    // Content 1: Mods (`wml i m a / ls / off / on`)
    let inst_dir = dir.join("versions").join("fabric-main");
    let local_jar = tmp.path().join("custom-mod.jar");
    fs::write(&local_jar, b"fake-local-mod-jar").unwrap();
    let mod_add = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "i", "m", "a"])
        .arg(&local_jar)
        .output()
        .expect("i m a");
    assert!(mod_add.status.success());

    let mod_off = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "i", "m", "off", "custom-mod"])
        .output()
        .expect("i m off");
    assert!(mod_off.status.success());
    let mod_on = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "i", "m", "on", "custom-mod"])
        .output()
        .expect("i m on");
    assert!(mod_on.status.success());

    // Also seed one Modrinth-tracked mod so `.mrpack` export tests both `files[]` AND `overrides/`!
    let tracked_jar = inst_dir.join("mods").join("sodium-fabric.jar");
    fs::write(&tracked_jar, b"sodium-bytes").unwrap();
    let tracked_sha = compute_file_sha512(&tracked_jar).unwrap();
    let mut meta = ModsMetadata::load(&inst_dir.join("mods-meta.json")).unwrap();
    meta.upsert(ModMetaEntry {
        filename: "sodium-fabric.jar".into(),
        source: ModSource::Modrinth,
        project_id: Some("AANobbMI".into()),
        slug: Some("sodium".into()),
        name: Some("Sodium".into()),
        version_id: Some("v1".into()),
        version_number: Some("0.6.0".into()),
        sha512: tracked_sha,
        sha1: None,
        download_url: Some("https://cdn.modrinth.com/data/AANobbMI/versions/v1/sodium-fabric.jar".into()),
        file_size: Some(12),
    });
    meta.save(&inst_dir.join("mods-meta.json")).unwrap();

    // Content 2: Servers (`wml i sv a / ls / rm` with `--textures enabled`)
    let sv_add = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args([
            "--json",
            "i",
            "sv",
            "a",
            "Hypixel",
            "mc.hypixel.net",
            "--textures",
            "enabled",
        ])
        .output()
        .expect("i sv a");
    assert!(sv_add.status.success());
    let sv_ls = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "i", "sv", "ls"])
        .output()
        .expect("i sv ls");
    let svj: serde_json::Value = serde_json::from_slice(&sv_ls.stdout).unwrap();
    assert_eq!(svj["data"]["servers"][0]["name"], "Hypixel");
    assert_eq!(svj["data"]["servers"][0]["accept_textures"], true);

    // Content 3: Worlds (`wml i w ls / in / ex / rm`)
    let world_dir = inst_dir.join("saves").join("my_world");
    fs::create_dir_all(&world_dir).unwrap();
    let level_nbt = NbtTag::Compound(vec![(
        "Data".into(),
        NbtTag::Compound(vec![
            ("LevelName".into(), NbtTag::String("Survival Home".into())),
            ("GameType".into(), NbtTag::Int(0)),
            ("Version".into(), NbtTag::Compound(vec![("Name".into(), NbtTag::String("1.21.4".into()))])),
        ]),
    )]);
    let raw_nbt = write_nbt("", &level_nbt).unwrap();
    let mut gz = GzEncoder::new(Vec::new(), Compression::default());
    gz.write_all(&raw_nbt).unwrap();
    fs::write(world_dir.join("level.dat"), gz.finish().unwrap()).unwrap();

    let w_in = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "i", "w", "in", "my_world"])
        .output()
        .expect("i w in");
    assert!(w_in.status.success());
    let wj: serde_json::Value = serde_json::from_slice(&w_in.stdout).unwrap();
    assert_eq!(wj["data"]["world"]["name"], "Survival Home");
    assert_eq!(wj["data"]["world"]["has_level_dat"], true);
    assert_eq!(wj["data"]["world"]["file_count"], 1);

    let w_zip = tmp.path().join("world-export.zip");
    let w_ex = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "i", "w", "ex", "my_world", "-o"])
        .arg(&w_zip)
        .output()
        .expect("i w ex");
    assert!(w_ex.status.success());
    assert!(w_zip.is_file());

    // Content 4: Resource packs & Shaders (local zip + local folder)
    let rp_dir = tmp.path().join("my-rp-folder");
    fs::create_dir_all(&rp_dir).unwrap();
    fs::write(rp_dir.join("pack.mcmeta"), b"{}").unwrap();
    let sh_zip = tmp.path().join("complementary.zip");
    fs::write(&sh_zip, b"fake-shader").unwrap();

    let rp_add = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "i", "rp", "a"])
        .arg(&rp_dir)
        .output()
        .expect("i rp a");
    assert!(rp_add.status.success());

    let sh_add = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "i", "sh", "a"])
        .arg(&sh_zip)
        .output()
        .expect("i sh a");
    assert!(sh_add.status.success());

    // Export standard Modrinth `.mrpack` (`wml i ex`)
    fs::create_dir_all(inst_dir.join("config")).unwrap();
    fs::write(inst_dir.join("config").join("mod.toml"), b"ok = true").unwrap();
    fs::create_dir_all(inst_dir.join("logs")).unwrap();
    fs::write(inst_dir.join("logs").join("latest.log"), b"ignored").unwrap();

    let mrpack = tmp.path().join("exported.mrpack");
    let ex_out = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args([
            "--json",
            "i",
            "ex",
            "1",
            "-o",
            &mrpack.display().to_string(),
            "--name",
            "Fabric Pack",
            "--pack-version",
            "2.0.0",
            "--summary",
            "Exported by WML",
            "--include-local",
        ])
        .output()
        .expect("i ex");
    assert!(
        ex_out.status.success(),
        "stderr: {}",
        String::from_utf8_lossy(&ex_out.stderr)
    );
    let exj: serde_json::Value = serde_json::from_slice(&ex_out.stdout).unwrap();
    assert_eq!(exj["module"], "inst");
    assert_eq!(exj["action"], "export");
    assert_eq!(exj["data"]["indexed_files"], 1);
    assert!(mrpack.is_file());

    let mut mr_zip = ZipArchive::new(File::open(&mrpack).unwrap()).unwrap();
    let mut idx_str = String::new();
    mr_zip
        .by_name("modrinth.index.json")
        .unwrap()
        .read_to_string(&mut idx_str)
        .unwrap();
    let idx: serde_json::Value = serde_json::from_str(&idx_str).unwrap();
    assert_eq!(idx["formatVersion"], 1);
    assert_eq!(idx["dependencies"]["minecraft"], "1.21.4");
    assert_eq!(idx["dependencies"]["fabric-loader"], "0.16.10");
    assert_eq!(idx["files"][0]["path"], "mods/sodium-fabric.jar");
    assert!(mr_zip.by_name("overrides/config/mod.toml").is_ok());
    assert!(mr_zip.by_name("overrides/mods/custom-mod.jar").is_ok());
    assert!(mr_zip.by_name("overrides/logs/latest.log").is_err());
    assert!(mr_zip.by_name("overrides/saves/my_world/level.dat").is_err());

    // Delete world, server, and instance cleanly
    assert!(wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["i", "w", "rm", "my_world", "-f"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["i", "sv", "rm", "1"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["i", "rm", "1", "-y"])
        .output()
        .unwrap()
        .status
        .success());
    assert!(!inst_dir.exists());
}

#[test]
fn wml_core_red_lines_no_i18n_no_clap_no_openssl_no_libdbus_no_hardcoded_client_id() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let crates_dir = manifest_dir.parent().expect("crates dir");
    let core_dir = crates_dir.join("wml-core");

    // 1. wml-core Cargo.toml checks
    let core_toml = fs::read_to_string(core_dir.join("Cargo.toml")).unwrap();
    for forbidden in ["clap", "indicatif", "openssl", "\"sync-secret-service\"", "libdbus"] {
        assert!(!core_toml.contains(forbidden), "wml-core must not depend on {forbidden}");
    }

    // 2. wml-core must NOT have src/i18n.rs
    assert!(
        !core_dir.join("src").join("i18n.rs").exists(),
        "wml-core/src/i18n.rs must be completely removed in v0.5.0"
    );

    // 3. No hardcoded DEFAULT_MSA_CLIENT_ID anywhere in crates/
    for entry in walkdir::WalkDir::new(crates_dir).into_iter().flatten() {
        if entry.file_type().is_file()
            && entry.path().extension().and_then(|s| s.to_str()) == Some("rs")
        {
            if entry.path().ends_with("cli_integration.rs") {
                continue;
            }
            let text = fs::read_to_string(entry.path()).unwrap_or_default();
            assert!(
                !text.contains("DEFAULT_MSA_CLIENT_ID"),
                "found forbidden hardcoded constant in {}",
                entry.path().display()
            );
        }
    }
}

#[test]
fn download_tuning_config_keys_and_cli_override_flags_work() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("game");
    let secrets = tmp.path().join("secrets");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir_all(&secrets).unwrap();

    // Verify CLI help exposes `--concurrency` and `--timeout` on download/install commands
    for sub in [
        &["i", "a", "-h"][..],
        &["i", "up", "-h"][..],
        &["i", "m", "a", "-h"][..],
        &["i", "m", "up", "-h"][..],
        &["j", "a", "-h"][..],
    ] {
        let out = wml_cmd(&secrets)
            .args(["--lang", "en"])
            .args(sub)
            .output()
            .expect("subcommand help");
        assert!(out.status.success());
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("--concurrency"), "missing --concurrency in {:?}:\n{text}", sub);
        assert!(text.contains("--timeout"), "missing --timeout in {:?}:\n{text}", sub);
    }

    // Verify download tuning keys persist via `wml c s` while preserving user comments
    fs::write(
        dir.join("config.toml"),
        "# Custom download profile\nschema_version = 1\nmax_concurrent_downloads = 12\n",
    )
    .unwrap();

    for (k, v) in [
        ("max_concurrent_downloads", "16"),
        ("connect_timeout_secs", "20"),
        ("read_timeout_secs", "45"),
        ("download_retries", "4"),
        ("progress_slots", "6"),
    ] {
        let set_out = wml_cmd(&secrets)
            .args(["--dir"])
            .arg(&dir)
            .args(["--json", "c", "s", k, v])
            .output()
            .expect("c s");
        assert!(
            set_out.status.success(),
            "c s {k} {v} failed: {}",
            String::from_utf8_lossy(&set_out.stderr)
        );
        let j: serde_json::Value = serde_json::from_slice(&set_out.stdout).unwrap();
        assert_eq!(j["data"]["key"], k);
        assert_eq!(j["data"]["value"], v);
    }

    let raw = fs::read_to_string(dir.join("config.toml")).unwrap();
    assert!(raw.contains("# Custom download profile"));
    assert!(raw.contains("max_concurrent_downloads = 16"));
    assert!(raw.contains("connect_timeout_secs = 20"));
    assert!(raw.contains("read_timeout_secs = 45"));
    assert!(raw.contains("download_retries = 4"));
    assert!(raw.contains("progress_slots = 6"));
}

#[test]
fn inst_mod_fix_scans_imports_and_clears_pending_mods_checklist() {
    let tmp = tempfile::tempdir().expect("tempdir");
    let dir = tmp.path().join("game");
    let secrets = tmp.path().join("secrets");
    let downloads = tmp.path().join("downloads");
    fs::create_dir_all(&dir).unwrap();
    fs::create_dir_all(&secrets).unwrap();
    fs::create_dir_all(&downloads).unwrap();

    seed_ready_instance(&dir, 1, "cf-pack", "neoforge", Some("21.1.100"));
    assert!(wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["i", "u", "1"])
        .output()
        .unwrap()
        .status
        .success());

    let inst_dir = dir.join("versions").join("cf-pack");
    let pending_json = serde_json::json!({
        "schema_version": 1,
        "modpack_name": "CF Test Pack",
        "items": [
            {
                "project_id": 100,
                "file_id": 200,
                "name": "Cool Mod",
                "file_name": "cool-mod.jar",
                "target_dir": "mods",
                "download_page_url": "https://www.curseforge.com/minecraft/mc-mods/cool-mod/download/200"
            },
            {
                "project_id": 101,
                "file_id": 201,
                "name": "Missing Pack",
                "file_name": "missing-pack.zip",
                "target_dir": "resourcepacks",
                "download_page_url": "https://www.curseforge.com/minecraft/texture-packs/missing/download/201"
            }
        ]
    });
    fs::write(
        inst_dir.join("pending-mods.json"),
        serde_json::to_string_pretty(&pending_json).unwrap(),
    )
    .unwrap();

    // Place browser-renamed copy of cool-mod.jar into downloads folder
    fs::write(downloads.join("cool-mod (1).jar"), b"fake-cool-mod-jar").unwrap();

    // Pass 1: `wml i m fx --from <downloads> --scan-only --json` imports cool-mod.jar, 1 remains
    let out1 = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "i", "m", "fx", "--scan-only", "--from"])
        .arg(&downloads)
        .output()
        .expect("i m fx");
    assert!(out1.status.success(), "stderr: {}", String::from_utf8_lossy(&out1.stderr));
    let j1: serde_json::Value = serde_json::from_slice(&out1.stdout).unwrap();
    assert_eq!(j1["module"], "inst");
    assert_eq!(j1["action"], "mod.fix");
    assert_eq!(j1["data"]["report"]["total"], 2);
    assert_eq!(j1["data"]["report"]["satisfied"], 1);
    assert_eq!(j1["data"]["report"]["newly_imported"], 1);
    assert_eq!(j1["data"]["report"]["remaining"], 1);
    assert!(inst_dir.join("mods").join("cool-mod.jar").is_file());
    assert!(inst_dir.join("pending-mods.json").is_file());

    // `wml i m ls --json` exposes `pending_count == 1`
    let mls = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "i", "m", "ls"])
        .output()
        .expect("i m ls");
    assert!(mls.status.success());
    let mj: serde_json::Value = serde_json::from_slice(&mls.stdout).unwrap();
    assert_eq!(mj["data"]["pending_count"], 1);

    // Pass 2: drop missing-pack.zip -> auto-imports into resourcepacks/ and deletes pending-mods.json
    fs::write(downloads.join("missing-pack.zip"), b"fake-rp-zip").unwrap();
    let out2 = wml_cmd(&secrets)
        .args(["--dir"])
        .arg(&dir)
        .args(["--json", "i", "m", "fx", "--scan-only", "--from"])
        .arg(&downloads)
        .output()
        .expect("i m fx 2");
    assert!(out2.status.success());
    let j2: serde_json::Value = serde_json::from_slice(&out2.stdout).unwrap();
    assert_eq!(j2["data"]["report"]["remaining"], 0);
    assert!(inst_dir.join("resourcepacks").join("missing-pack.zip").is_file());
    assert!(!inst_dir.join("pending-mods.json").exists());
}

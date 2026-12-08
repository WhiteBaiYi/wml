use std::collections::BTreeMap;
use std::fs;

use serde::{Deserialize, Serialize};

use crate::auth::{resolve_client_id, AccountStore};
use crate::config::{Config, LauncherState, StoragePaths};
use crate::launch::discover_all_javas;
use crate::minecraft::InstanceRegistry;

/// Structured ASCII banner and runtime environment metadata (`wml tools banner`).
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BannerInfo {
    pub ascii_art: Vec<String>,
    pub version: String,
    pub os: String,
    pub arch: String,
}

/// Builds the official WML ASCII art banner and platform metadata.
pub fn build_banner() -> BannerInfo {
    BannerInfo {
        ascii_art: vec![
            r" __        __  __  __   _     ".to_string(),
            r" \ \      / / |  \/  | | |    ".to_string(),
            r"  \ \ /\ / /  | |\/| | | |    ".to_string(),
            r"   \ V  V /   | |  | | | |___ ".to_string(),
            r"    \_/\_/    |_|  |_| |_____|".to_string(),
        ],
        version: env!("CARGO_PKG_VERSION").to_string(),
        os: std::env::consts::OS.to_string(),
        arch: std::env::consts::ARCH.to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DoctorCheckStatus {
    Pass,
    Warn,
    Fail,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorCheck {
    pub id: String,
    pub status: DoctorCheckStatus,
    pub value: String,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub params: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DoctorReport {
    pub healthy: bool,
    pub passed: usize,
    pub warnings: usize,
    pub failures: usize,
    pub checks: Vec<DoctorCheck>,
}

/// Runs a structured environment health check across configuration, credentials,
/// Java runtimes, Client ID resolution, and default instance integrity.
pub fn run_doctor(
    paths: &StoragePaths,
    config: &Config,
    state: &LauncherState,
    account_store: &AccountStore,
    registry: &InstanceRegistry,
    env_client_id: Option<&str>,
) -> DoctorReport {
    let mut checks = Vec::new();

    // 1. Configuration & data directories writability
    let cfg_writable = check_dir_writable(&paths.config_dir);
    let data_writable = check_dir_writable(&paths.data_dir);
    let mut dir_params = BTreeMap::new();
    dir_params.insert("config_dir".into(), paths.config_dir.display().to_string());
    dir_params.insert("data_dir".into(), paths.data_dir.display().to_string());
    dir_params.insert(
        "config_exists".into(),
        paths.config_file().is_file().to_string(),
    );
    checks.push(DoctorCheck {
        id: "config_dir".into(),
        status: if cfg_writable && data_writable {
            DoctorCheckStatus::Pass
        } else {
            DoctorCheckStatus::Fail
        },
        value: paths.config_dir.display().to_string(),
        params: dir_params,
    });

    // 2. Credential storage isolation & saved accounts
    let secrets_isolated = !paths.secrets_dir.starts_with(&paths.data_dir);
    let accounts = account_store.list_summaries().unwrap_or_default();
    let backend_summary = accounts
        .first()
        .map(|a| a.storage.to_string())
        .unwrap_or_else(|| "keyring_or_encrypted_file".to_string());
    let mut cred_params = BTreeMap::new();
    cred_params.insert("secrets_dir".into(), paths.secrets_dir.display().to_string());
    cred_params.insert("isolated".into(), secrets_isolated.to_string());
    cred_params.insert("accounts".into(), accounts.len().to_string());
    cred_params.insert("backend".into(), backend_summary.clone());
    checks.push(DoctorCheck {
        id: "credential_storage".into(),
        status: if secrets_isolated {
            DoctorCheckStatus::Pass
        } else {
            DoctorCheckStatus::Warn
        },
        value: backend_summary,
        params: cred_params,
    });

    // 3. Java runtime discovery
    let javas = discover_all_javas(paths);
    let mut majors: Vec<u32> = javas.iter().map(|j| j.major_version).collect();
    majors.sort_unstable();
    majors.dedup();
    let majors_str = if majors.is_empty() {
        "none".to_string()
    } else {
        majors
            .iter()
            .map(|m| m.to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let mut java_params = BTreeMap::new();
    java_params.insert("count".into(), javas.len().to_string());
    java_params.insert("majors".into(), majors_str.clone());
    java_params.insert("selection".into(), config.java.selection.clone());
    checks.push(DoctorCheck {
        id: "java_detection".into(),
        status: if javas.is_empty() {
            DoctorCheckStatus::Warn
        } else {
            DoctorCheckStatus::Pass
        },
        value: if javas.is_empty() {
            "none".into()
        } else {
            format!("{} ({})", javas.len(), majors_str)
        },
        params: java_params,
    });

    // 4. Microsoft OAuth2 Client ID availability & source
    let client_id_source = if env_client_id.map(|s| !s.trim().is_empty()).unwrap_or(false) {
        Some("env")
    } else if config
        .msa_client_id
        .as_deref()
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
    {
        Some("config")
    } else if option_env!("WML_MSA_CLIENT_ID")
        .map(|s| !s.trim().is_empty())
        .unwrap_or(false)
    {
        Some("embedded")
    } else {
        None
    };
    let client_id_ok = resolve_client_id(config.msa_client_id.as_deref(), env_client_id).is_ok();
    let mut cid_params = BTreeMap::new();
    cid_params.insert(
        "source".into(),
        client_id_source.unwrap_or("missing").to_string(),
    );
    checks.push(DoctorCheck {
        id: "client_id".into(),
        status: if client_id_ok {
            DoctorCheckStatus::Pass
        } else {
            DoctorCheckStatus::Warn
        },
        value: client_id_source.unwrap_or("missing").to_string(),
        params: cid_params,
    });

    // 5. Default instance health
    let mut inst_params = BTreeMap::new();
    inst_params.insert("total_instances".into(), registry.instances.len().to_string());
    let inst_check = match state.selected_instance.as_deref() {
        None => DoctorCheck {
            id: "default_instance".into(),
            status: DoctorCheckStatus::Warn,
            value: "none".into(),
            params: inst_params,
        },
        Some(name) => match registry.get(name) {
            Ok(inst) => {
                let has_version_json = inst.version_json_path(paths).is_file();
                let has_client_jar = inst.client_jar_path(paths).is_file();
                inst_params.insert("instance".into(), inst.name.clone());
                inst_params.insert("id".into(), inst.id.to_string());
                inst_params.insert("version_json".into(), has_version_json.to_string());
                inst_params.insert("client_jar".into(), has_client_jar.to_string());
                DoctorCheck {
                    id: "default_instance".into(),
                    status: if has_version_json && has_client_jar {
                        DoctorCheckStatus::Pass
                    } else {
                        DoctorCheckStatus::Fail
                    },
                    value: inst.name.clone(),
                    params: inst_params,
                }
            }
            Err(_) => {
                inst_params.insert("instance".into(), name.to_string());
                inst_params.insert("missing_from_registry".into(), "true".into());
                DoctorCheck {
                    id: "default_instance".into(),
                    status: DoctorCheckStatus::Fail,
                    value: name.to_string(),
                    params: inst_params,
                }
            }
        },
    };
    checks.push(inst_check);

    let passed = checks
        .iter()
        .filter(|c| c.status == DoctorCheckStatus::Pass)
        .count();
    let warnings = checks
        .iter()
        .filter(|c| c.status == DoctorCheckStatus::Warn)
        .count();
    let failures = checks
        .iter()
        .filter(|c| c.status == DoctorCheckStatus::Fail)
        .count();

    DoctorReport {
        healthy: failures == 0,
        passed,
        warnings,
        failures,
        checks,
    }
}

fn check_dir_writable(dir: &std::path::Path) -> bool {
    if !dir.exists() {
        if fs::create_dir_all(dir).is_err() {
            return false;
        }
    }
    let probe = dir.join(format!(".wml-doctor-probe-{}", std::process::id()));
    let ok = fs::write(&probe, b"ok").is_ok();
    let _ = fs::remove_file(&probe);
    ok
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_banner_and_runs_doctor_checks() {
        let banner = build_banner();
        assert!(!banner.ascii_art.is_empty());
        assert_eq!(banner.version, env!("CARGO_PKG_VERSION"));

        let tmp = tempfile::tempdir().unwrap();
        let mut paths = StoragePaths::resolve(Some(&tmp.path().join("data"))).unwrap();
        paths.secrets_dir = tmp.path().join("secrets");
        let cfg = Config::default();
        let state = LauncherState::default();
        let store = AccountStore::encrypted_file_only(paths.secrets_dir.clone());
        let reg = InstanceRegistry::default();

        let report = run_doctor(&paths, &cfg, &state, &store, &reg, Some("test-client-id"));
        assert!(report.healthy);
        assert_eq!(report.checks.len(), 5);
        assert_eq!(report.checks[0].id, "config_dir");
        assert_eq!(report.checks[0].status, DoctorCheckStatus::Pass);
        assert_eq!(report.checks[1].id, "credential_storage");
        assert_eq!(report.checks[1].status, DoctorCheckStatus::Pass);
        assert_eq!(report.checks[3].id, "client_id");
        assert_eq!(report.checks[3].status, DoctorCheckStatus::Pass);
        assert_eq!(report.checks[3].value, "env");
    }
}

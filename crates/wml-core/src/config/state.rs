use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::config::atomic::atomic_write_str;
use crate::error::{Result, WmlError};

pub const STATE_SCHEMA_VERSION: u32 = 1;

fn default_schema_version() -> u32 {
    STATE_SCHEMA_VERSION
}

/// High-frequency mutable launcher state stored separately in `data_dir/state.json`
/// so user-edited `config.toml` is never dirtied by routine selection switches.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct LauncherState {
    #[serde(default = "default_schema_version")]
    pub schema_version: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_instance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected_account: Option<String>,
}

impl Default for LauncherState {
    fn default() -> Self {
        Self {
            schema_version: STATE_SCHEMA_VERSION,
            selected_instance: None,
            selected_account: None,
        }
    }
}

impl LauncherState {
    pub fn load(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let content = fs::read_to_string(path).map_err(|e| WmlError::io_path(path, e))?;
        let mut state: Self = serde_json::from_str(&content)
            .map_err(|e| WmlError::json(format!("reading state '{}'", path.display()), e))?;
        if state.schema_version == 0 {
            state.schema_version = STATE_SCHEMA_VERSION;
        }
        Ok(state)
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let mut copy = self.clone();
        copy.schema_version = STATE_SCHEMA_VERSION;
        let content = serde_json::to_string_pretty(&copy)
            .map_err(|e| WmlError::json("serializing launcher state", e))?;
        atomic_write_str(path, &content)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn launcher_state_roundtrip() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let path = tmp.path().join("state.json");
        let state = LauncherState {
            schema_version: 1,
            selected_instance: Some("1.21.4".into()),
            selected_account: Some("Steve".into()),
        };
        state.save(&path).expect("save");
        let loaded = LauncherState::load(&path).expect("load");
        assert_eq!(loaded.schema_version, 1);
        assert_eq!(loaded.selected_instance.as_deref(), Some("1.21.4"));
        assert_eq!(loaded.selected_account.as_deref(), Some("Steve"));
    }
}

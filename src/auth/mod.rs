use std::fmt;

use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};

use crate::error::{Result, WmlError};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AccountType {
    Offline,
    Microsoft,
}

impl fmt::Display for AccountType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Offline => write!(f, "offline"),
            Self::Microsoft => write!(f, "microsoft"),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub account_type: AccountType,
    pub username: String,
    /// Undashed 32-char lowercase hex UUID used by Minecraft (`--uuid`).
    pub uuid: String,
    /// Access token (`0` for offline accounts; Minecraft JWT for Microsoft accounts).
    #[serde(default = "default_offline_token")]
    pub access_token: String,
    /// Optional OAuth2 refresh token for future Microsoft account support.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
}

fn default_offline_token() -> String {
    "0".to_string()
}

impl Account {
    /// Creates an offline account with the standard Minecraft UUIDv3 (`OfflinePlayer:<username>`).
    pub fn offline(username: impl Into<String>) -> Self {
        let username = username.into();
        let uuid = offline_uuid(&username);
        Self {
            account_type: AccountType::Offline,
            username,
            uuid,
            access_token: default_offline_token(),
            refresh_token: None,
        }
    }

    pub fn user_type_arg(&self) -> &'static str {
        match self.account_type {
            AccountType::Offline => "legacy",
            AccountType::Microsoft => "msa",
        }
    }
}

/// Computes the canonical Minecraft offline UUID (UUIDv3 over `"OfflinePlayer:<username>"`).
pub fn offline_uuid(username: &str) -> String {
    let mut hasher = Md5::new();
    hasher.update(format!("OfflinePlayer:{username}").as_bytes());
    let mut bytes: [u8; 16] = hasher.finalize().into();
    // Set RFC 4122 version 3 (MD5) and variant 1 bits.
    bytes[6] = (bytes[6] & 0x0f) | 0x30;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    let mut hex = String::with_capacity(32);
    for b in bytes {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

/// Placeholder helper documenting the Microsoft / Mojang official login flow.
/// Once the project's Azure Client ID is approved via Mojang's Minecraft Services allowlist,
/// this hook will perform Device Code / PKCE OAuth2 -> XBL -> XSTS -> Minecraft Services auth.
pub fn begin_microsoft_login(client_id: Option<&str>) -> Result<Account> {
    match client_id {
        Some(id) if !id.trim().is_empty() => Err(WmlError::Account(format!(
            "Microsoft official authentication with client_id '{id}' is pending Mojang Minecraft Services allowlist integration. Offline accounts are active by default."
        ))),
        _ => Err(WmlError::Account(
            "Microsoft official authentication is not configured yet (no msa_client_id). Set `msa_client_id` after Mojang allowlist approval, or use offline accounts with `wml account add-offline <username>`."
                .into(),
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_uuid_matches_minecraft_standard() {
        // Known Minecraft OfflinePlayer:Notch UUIDv3: b50ad385-829d-3141-a216-7e7d7539ba7f
        assert_eq!(offline_uuid("Notch"), "b50ad385829d3141a2167e7d7539ba7f");
        assert_eq!(offline_uuid("Steve").len(), 32);
    }
}

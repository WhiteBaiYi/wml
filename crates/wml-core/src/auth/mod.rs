pub mod skins;
pub mod store;

use std::time::Duration;

use chrono::{DateTime, Utc};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tracing::{debug, info};

use crate::error::{Result, WmlError};
use crate::events::{CoreEvent, EventSink};

pub use skins::{
    fetch_public_skin_profile_by_uuid, fetch_skin_profile, fetch_texture_data_url,
    hide_active_cape, import_wardrobe_skin, import_wardrobe_skin_bytes, list_wardrobe_skins,
    remove_wardrobe_skin, reset_skin, set_active_cape, upload_skin_bytes, upload_skin_file,
    validate_skin_png_bytes, wardrobe_skin_data_url, MinecraftSkinProfile, RemoteCapeInfo,
    RemoteSkinInfo, SkinVariant, SkinWardrobe, WardrobeSkinEntry,
};
pub use store::{AccountStore, AccountSummary, CredentialBackend, SaveAccountOutcome};

const DEVICE_CODE_URL: &str =
    "https://login.microsoftonline.com/consumers/oauth2/v2.0/devicecode";
const OAUTH_TOKEN_URL: &str = "https://login.microsoftonline.com/consumers/oauth2/v2.0/token";
const XBL_AUTH_URL: &str = "https://user.auth.xboxlive.com/user/authenticate";
const XSTS_AUTH_URL: &str = "https://xsts.auth.xboxlive.com/xsts/authorize";
const MC_LOGIN_XBOX_URL: &str = "https://api.minecraftservices.com/authentication/login_with_xbox";
const MC_ENTITLEMENTS_URL: &str = "https://api.minecraftservices.com/entitlements/mcstore";
const MC_PROFILE_URL: &str = "https://api.minecraftservices.com/minecraft/profile";
const OAUTH_SCOPE: &str = "XboxLive.signin offline_access";

/// Authenticated player account verified via Microsoft OAuth2, Xbox Live, XSTS,
/// Minecraft Services entitlements, and official profile lookup.
///
/// Offline or unauthenticated accounts are intentionally unsupported in compliance with
/// Mojang's EULA and AppID review requirements.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Account {
    pub username: String,
    /// Undashed 32-char lowercase hex official profile UUID (`--uuid`).
    pub uuid: String,
    /// Official Minecraft Services access JWT (`--accessToken`).
    pub access_token: String,
    /// Microsoft OAuth2 refresh token for silent re-authentication.
    pub refresh_token: String,
    /// UTC timestamp when `access_token` expires.
    pub expires_at: DateTime<Utc>,
    /// True only after `/entitlements/mcstore` AND `/minecraft/profile` succeeded.
    pub ownership_verified: bool,
    /// Optional Xbox user hash / XUID.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xuid: Option<String>,
}

impl Account {
    /// Returns true only when this account holds a verified, non-expired official session token.
    pub fn is_token_valid(&self) -> bool {
        let token = self.access_token.trim();
        self.ownership_verified
            && !token.is_empty()
            && token != "0"
            && !self.uuid.trim().is_empty()
            && self.expires_at > Utc::now() + chrono::Duration::seconds(60)
    }

    pub fn user_type_arg(&self) -> &'static str {
        "msa"
    }
}

/// Resolves the Azure Application (Client) ID strictly in priority order:
/// `WML_MSA_CLIENT_ID` runtime env > `config.toml` `msa_client_id` > compile-time `option_env!("WML_MSA_CLIENT_ID")`.
pub fn resolve_client_id(
    config_client_id: Option<&str>,
    env_client_id: Option<&str>,
) -> Result<String> {
    resolve_client_id_with_compiled(
        config_client_id,
        env_client_id,
        option_env!("WML_MSA_CLIENT_ID"),
    )
}

fn resolve_client_id_with_compiled(
    config_client_id: Option<&str>,
    env_client_id: Option<&str>,
    compiled_client_id: Option<&str>,
) -> Result<String> {
    if let Some(id) = env_client_id {
        let trimmed = id.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    if let Some(id) = config_client_id {
        let trimmed = id.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    if let Some(compiled) = compiled_client_id {
        let trimmed = compiled.trim();
        if !trimmed.is_empty() {
            return Ok(trimmed.to_string());
        }
    }
    Err(WmlError::ClientIdMissing)
}

#[derive(Debug, Deserialize)]
struct DeviceCodeResponse {
    device_code: String,
    user_code: String,
    verification_uri: String,
    expires_in: u64,
    #[serde(default = "default_interval")]
    interval: u64,
}

fn default_interval() -> u64 {
    5
}

#[derive(Debug, Deserialize)]
struct OAuthTokenResponse {
    #[serde(default)]
    access_token: Option<String>,
    #[serde(default)]
    refresh_token: Option<String>,
    #[serde(default)]
    error: Option<String>,
    #[serde(default)]
    error_description: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct XboxAuthResponse {
    token: String,
    display_claims: XboxDisplayClaims,
}

#[derive(Debug, Deserialize)]
struct XboxDisplayClaims {
    xui: Vec<XboxXuiClaim>,
}

#[derive(Debug, Deserialize)]
struct XboxXuiClaim {
    uhs: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "PascalCase")]
struct XstsErrorResponse {
    #[serde(default)]
    x_err: u64,
    #[serde(default)]
    message: String,
}

#[derive(Debug, Deserialize)]
struct McLoginResponse {
    access_token: String,
    expires_in: i64,
}

#[derive(Debug, Deserialize)]
struct EntitlementsResponse {
    #[serde(default)]
    items: Vec<EntitlementItem>,
}

#[derive(Debug, Deserialize)]
struct EntitlementItem {
    name: String,
}

#[derive(Debug, Deserialize)]
struct McProfileResponse {
    id: String,
    name: String,
}

fn build_auth_client() -> Result<Client> {
    Client::builder()
        .user_agent(format!("wml/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| WmlError::Network {
            url: "auth-http-client".into(),
            message: e.to_string(),
        })
}

/// Interactive Microsoft OAuth2 Device Code login followed by Xbox Live, XSTS,
/// Minecraft Services authentication, and mandatory Java Edition ownership verification.
pub async fn login_microsoft_device_code(client_id: &str, sink: &dyn EventSink) -> Result<Account> {
    let client = build_auth_client()?;

    let dc_resp = client
        .post(DEVICE_CODE_URL)
        .form(&[("client_id", client_id), ("scope", OAUTH_SCOPE)])
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: DEVICE_CODE_URL.into(),
            message: e.to_string(),
        })?;

    if !dc_resp.status().is_success() {
        let status = dc_resp.status().as_u16();
        let body = dc_resp.text().await.unwrap_or_default();
        return Err(WmlError::Account(format!(
            "Microsoft device code request failed (HTTP {status}): {body}"
        )));
    }

    let dc: DeviceCodeResponse = dc_resp
        .json()
        .await
        .map_err(|e| WmlError::Account(format!("Failed to parse device code response: {e}")))?;

    sink.emit(CoreEvent::DeviceCodePrompt {
        verification_uri: dc.verification_uri,
        user_code: dc.user_code,
    });

    let deadline = tokio::time::Instant::now() + Duration::from_secs(dc.expires_in);
    let mut poll_secs = dc.interval.max(3);

    loop {
        if tokio::time::Instant::now() >= deadline {
            return Err(WmlError::Account(
                "Sign-in timed out: device code expired. Please run `wml auth login` again.".into(),
            ));
        }

        tokio::time::sleep(Duration::from_secs(poll_secs)).await;

        let tok_resp = client
            .post(OAUTH_TOKEN_URL)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
                ("client_id", client_id),
                ("device_code", dc.device_code.as_str()),
            ])
            .send()
            .await
            .map_err(|e| WmlError::Network {
                url: OAUTH_TOKEN_URL.into(),
                message: e.to_string(),
            })?;

        let tok: OAuthTokenResponse = tok_resp
            .json()
            .await
            .map_err(|e| WmlError::Account(format!("Failed to parse OAuth token response: {e}")))?;

        if let (Some(ms_access), Some(ms_refresh)) = (tok.access_token, tok.refresh_token) {
            return complete_auth_and_verify_ownership(&client, &ms_access, &ms_refresh).await;
        }

        match tok.error.as_deref() {
            Some("authorization_pending") => continue,
            Some("slow_down") => {
                poll_secs = (poll_secs + 5).min(30);
                continue;
            }
            Some("authorization_declined") => {
                return Err(WmlError::Cancelled);
            }
            Some("expired_token") => {
                return Err(WmlError::Account(
                    "Device code expired; please sign in again.".into(),
                ));
            }
            Some(err_code) => {
                let desc = tok.error_description.unwrap_or_default();
                return Err(WmlError::Account(format!(
                    "Microsoft OAuth error ({err_code}): {desc}"
                )));
            }
            None => {
                return Err(WmlError::Account(
                    "Microsoft OAuth returned an incomplete token response".into(),
                ));
            }
        }
    }
}

/// Refreshes an existing Microsoft account session and re-verifies game ownership & profile.
pub async fn refresh_microsoft_account(client_id: &str, refresh_token: &str) -> Result<Account> {
    if refresh_token.trim().is_empty() {
        return Err(WmlError::AuthenticationRequired);
    }
    let client = build_auth_client()?;

    let resp = client
        .post(OAUTH_TOKEN_URL)
        .form(&[
            ("grant_type", "refresh_token"),
            ("client_id", client_id),
            ("refresh_token", refresh_token),
            ("scope", OAUTH_SCOPE),
        ])
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: OAUTH_TOKEN_URL.into(),
            message: e.to_string(),
        })?;

    let tok: OAuthTokenResponse = resp
        .json()
        .await
        .map_err(|e| WmlError::Account(format!("Failed to parse OAuth refresh response: {e}")))?;

    let Some(ms_access) = tok.access_token else {
        let code = tok.error.unwrap_or_else(|| "refresh_failed".into());
        let desc = tok.error_description.unwrap_or_default();
        return Err(WmlError::Account(format!(
            "Microsoft token refresh failed ({code}): {desc}"
        )));
    };
    let next_refresh = tok
        .refresh_token
        .unwrap_or_else(|| refresh_token.to_string());

    complete_auth_and_verify_ownership(&client, &ms_access, &next_refresh).await
}

async fn complete_auth_and_verify_ownership(
    client: &Client,
    ms_access_token: &str,
    ms_refresh_token: &str,
) -> Result<Account> {
    // 1. Xbox Live authentication
    debug!("authenticating with Xbox Live");
    let xbl_payload = json!({
        "Properties": {
            "AuthMethod": "RPS",
            "SiteName": "user.auth.xboxlive.com",
            "RpsTicket": format!("d={ms_access_token}")
        },
        "RelyingParty": "http://auth.xboxlive.com",
        "TokenType": "JWT"
    });
    let xbl_resp = client
        .post(XBL_AUTH_URL)
        .header("Accept", "application/json")
        .json(&xbl_payload)
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: XBL_AUTH_URL.into(),
            message: e.to_string(),
        })?;
    if !xbl_resp.status().is_success() {
        return Err(WmlError::HttpStatus {
            url: XBL_AUTH_URL.into(),
            status: xbl_resp.status().as_u16(),
        });
    }
    let xbl: XboxAuthResponse = xbl_resp
        .json()
        .await
        .map_err(|e| WmlError::Account(format!("Failed to parse Xbox Live response: {e}")))?;
    let uhs = xbl
        .display_claims
        .xui
        .first()
        .map(|c| c.uhs.clone())
        .ok_or_else(|| WmlError::Account("Xbox Live response missing user hash (uhs)".into()))?;

    // 2. XSTS token authorization
    debug!("authorizing XSTS token");
    let xsts_payload = json!({
        "Properties": {
            "SandboxId": "RETAIL",
            "UserTokens": [xbl.token]
        },
        "RelyingParty": "rp://api.minecraftservices.com/",
        "TokenType": "JWT"
    });
    let xsts_resp = client
        .post(XSTS_AUTH_URL)
        .header("Accept", "application/json")
        .json(&xsts_payload)
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: XSTS_AUTH_URL.into(),
            message: e.to_string(),
        })?;
    if !xsts_resp.status().is_success() {
        let status = xsts_resp.status().as_u16();
        let body = xsts_resp.text().await.unwrap_or_default();
        if let Ok(err_obj) = serde_json::from_str::<XstsErrorResponse>(&body) {
            return Err(WmlError::Account(map_xsts_error(
                err_obj.x_err,
                &err_obj.message,
            )));
        }
        return Err(WmlError::HttpStatus {
            url: XSTS_AUTH_URL.into(),
            status,
        });
    }
    let xsts: XboxAuthResponse = xsts_resp
        .json()
        .await
        .map_err(|e| WmlError::Account(format!("Failed to parse XSTS response: {e}")))?;

    // 3. Exchange XSTS token for Minecraft Services JWT
    debug!("exchanging XSTS token for Minecraft Services token");
    let mc_login_resp = client
        .post(MC_LOGIN_XBOX_URL)
        .json(&json!({
            "identityToken": format!("XBL3.0 x={uhs};{}", xsts.token)
        }))
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: MC_LOGIN_XBOX_URL.into(),
            message: e.to_string(),
        })?;
    if !mc_login_resp.status().is_success() {
        return Err(WmlError::HttpStatus {
            url: MC_LOGIN_XBOX_URL.into(),
            status: mc_login_resp.status().as_u16(),
        });
    }
    let mc_login: McLoginResponse = mc_login_resp.json().await.map_err(|e| {
        WmlError::Account(format!("Failed to parse Minecraft Services token response: {e}"))
    })?;

    // 4. Mandatory game ownership check (`/entitlements/mcstore`)
    debug!("verifying game entitlements");
    let ent_resp = client
        .get(MC_ENTITLEMENTS_URL)
        .bearer_auth(&mc_login.access_token)
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: MC_ENTITLEMENTS_URL.into(),
            message: e.to_string(),
        })?;
    if !ent_resp.status().is_success() {
        return Err(WmlError::OwnershipNotVerified {
            reason: format!("entitlement check returned HTTP {}", ent_resp.status().as_u16()),
        });
    }
    let ent_body = ent_resp.text().await.unwrap_or_default();
    if !verify_entitlements_payload(&ent_body)? {
        return Err(WmlError::OwnershipNotVerified {
            reason: "account does not hold a valid Java Edition license entitlement".into(),
        });
    }

    // 5. Fetch & verify official player profile (`/minecraft/profile`)
    debug!("verifying official player profile");
    let prof_resp = client
        .get(MC_PROFILE_URL)
        .bearer_auth(&mc_login.access_token)
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: MC_PROFILE_URL.into(),
            message: e.to_string(),
        })?;
    if !prof_resp.status().is_success() {
        return Err(WmlError::OwnershipNotVerified {
            reason: format!(
                "player profile lookup failed with HTTP {} (account may not own Java Edition)",
                prof_resp.status().as_u16()
            ),
        });
    }
    let profile: McProfileResponse = prof_resp
        .json()
        .await
        .map_err(|e| WmlError::Account(format!("Failed to parse player profile: {e}")))?;

    if profile.id.trim().is_empty() || profile.name.trim().is_empty() {
        return Err(WmlError::OwnershipNotVerified {
            reason: "received empty player profile id or username".into(),
        });
    }

    let expires_at = Utc::now() + chrono::Duration::seconds(mc_login.expires_in.max(60));
    info!(username = %profile.name, "verified official account and game ownership");

    Ok(Account {
        username: profile.name,
        uuid: profile.id,
        access_token: mc_login.access_token,
        refresh_token: ms_refresh_token.to_string(),
        expires_at,
        ownership_verified: true,
        xuid: Some(uhs),
    })
}

/// Validates that the `/entitlements/mcstore` payload proves Java Edition ownership.
pub fn verify_entitlements_payload(raw_json: &str) -> Result<bool> {
    let parsed: EntitlementsResponse = serde_json::from_str(raw_json)
        .map_err(|e| WmlError::json("parsing entitlements response", e))?;
    Ok(parsed
        .items
        .iter()
        .any(|item| item.name == "product_minecraft" || item.name == "game_minecraft"))
}

pub fn map_xsts_error(x_err: u64, fallback_msg: &str) -> String {
    match x_err {
        2148916233 => {
            "This Microsoft account does not have an Xbox profile yet. Create one at xbox.com first."
                .into()
        }
        2148916235 => "Xbox Live is not available in this account's region.".into(),
        2148916236 | 2148916237 => {
            "This account requires adult verification on the Xbox website.".into()
        }
        2148916238 => {
            "This is a child account and must be added to a Microsoft Family group by an adult."
                .into()
        }
        _ => format!("XSTS authentication error ({x_err}): {fallback_msg}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_entitlements_ownership_strictly() {
        let valid = r#"{"items":[{"name":"product_minecraft"},{"name":"game_minecraft"}]}"#;
        assert!(verify_entitlements_payload(valid).expect("parse"));

        let empty = r#"{"items":[]}"#;
        assert!(!verify_entitlements_payload(empty).expect("parse"));

        let unrelated = r#"{"items":[{"name":"other_product"}]}"#;
        assert!(!verify_entitlements_payload(unrelated).expect("parse"));
    }

    #[test]
    fn resolves_client_id_with_strict_priority_and_no_hardcoded_fallback() {
        // 1. Runtime env > config.toml > compile-time env
        assert_eq!(
            resolve_client_id_with_compiled(Some("cfg-id"), Some("env-id"), Some("compiled-id"))
                .expect("env wins"),
            "env-id"
        );
        // 2. Blank env falls through to config.toml
        assert_eq!(
            resolve_client_id_with_compiled(Some("cfg-id"), Some("   "), Some("compiled-id"))
                .expect("cfg wins"),
            "cfg-id"
        );
        // 3. Missing/blank config falls through to compile-time env
        assert_eq!(
            resolve_client_id_with_compiled(None, None, Some("compiled-id"))
                .expect("compiled wins"),
            "compiled-id"
        );
        assert_eq!(
            resolve_client_id_with_compiled(Some(""), Some(""), Some("compiled-id"))
                .expect("compiled wins over empty"),
            "compiled-id"
        );
        // 4. All unset returns ClientIdMissing (no hardcoded UUID)
        assert!(matches!(
            resolve_client_id_with_compiled(None, None, None),
            Err(WmlError::ClientIdMissing)
        ));
        assert!(matches!(
            resolve_client_id_with_compiled(Some(" "), Some(""), Some(" ")),
            Err(WmlError::ClientIdMissing)
        ));
    }

    #[test]
    fn rejects_unverified_or_expired_or_dummy_tokens() {
        let valid = Account {
            username: "Steve".into(),
            uuid: "069a79f444e94726a5befca90e38aaf5".into(),
            access_token: "eyJhbGciOiJSUzI1NiJ9.valid.token".into(),
            refresh_token: "M.R3_BAY.refresh".into(),
            expires_at: Utc::now() + chrono::Duration::hours(12),
            ownership_verified: true,
            xuid: Some("12345".into()),
        };
        assert!(valid.is_token_valid());

        let mut dummy = valid.clone();
        dummy.access_token = "0".into();
        assert!(!dummy.is_token_valid());

        let mut unverified = valid.clone();
        unverified.ownership_verified = false;
        assert!(!unverified.is_token_valid());

        let mut expired = valid;
        expired.expires_at = Utc::now() - chrono::Duration::minutes(5);
        assert!(!expired.is_token_valid());
    }
}

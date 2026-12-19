use std::fmt;
use std::fs;
use std::path::Path;
use std::str::FromStr;
use std::time::Duration;

use base64::Engine as _;
use chrono::{DateTime, Utc};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::config::{atomic_write_bytes, atomic_write_str};
use crate::error::{Result, WmlError};

pub const MINECRAFT_SERVICES_BASE: &str = "https://api.minecraftservices.com";
pub const MOJANG_SESSION_SERVER_BASE: &str = "https://sessionserver.mojang.com";
pub const SKINS_WARDROBE_SCHEMA_VERSION: u32 = 1;
pub const MAX_SKIN_PNG_BYTES: usize = 512 * 1024;

fn default_skins_schema_version() -> u32 {
    SKINS_WARDROBE_SCHEMA_VERSION
}

/// Official Minecraft player skin model variant (`classic` 4px arms vs `slim` 3px Alex arms).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SkinVariant {
    #[default]
    Classic,
    Slim,
}

impl SkinVariant {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Slim => "slim",
        }
    }
}

impl fmt::Display for SkinVariant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for SkinVariant {
    type Err = WmlError;

    fn from_str(s: &str) -> Result<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "classic" | "steve" | "default" => Ok(Self::Classic),
            "slim" | "alex" => Ok(Self::Slim),
            other => Err(WmlError::Config(format!(
                "Invalid skin variant '{other}'. Use 'classic' or 'slim'."
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteSkinInfo {
    pub id: String,
    pub state: String,
    pub url: String,
    pub variant: SkinVariant,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteCapeInfo {
    pub id: String,
    pub state: String,
    pub url: String,
    pub alias: String,
    pub active: bool,
}

/// Official Minecraft Services profile skin & cape state.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MinecraftSkinProfile {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_skin: Option<RemoteSkinInfo>,
    #[serde(default)]
    pub skins: Vec<RemoteSkinInfo>,
    #[serde(default)]
    pub capes: Vec<RemoteCapeInfo>,
}

/// Entry stored in `data_dir/skins/skins.json` for the local 2D skin wardrobe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WardrobeSkinEntry {
    pub id: String,
    pub name: String,
    pub variant: SkinVariant,
    pub file_name: String,
    pub width: u32,
    pub height: u32,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkinWardrobe {
    #[serde(default = "default_skins_schema_version")]
    pub schema_version: u32,
    #[serde(default)]
    pub skins: Vec<WardrobeSkinEntry>,
}

impl Default for SkinWardrobe {
    fn default() -> Self {
        Self {
            schema_version: SKINS_WARDROBE_SCHEMA_VERSION,
            skins: Vec::new(),
        }
    }
}

impl SkinWardrobe {
    pub fn load(index_path: &Path) -> Result<Self> {
        if !index_path.is_file() {
            return Ok(Self::default());
        }
        let raw = fs::read_to_string(index_path).map_err(|e| WmlError::io_path(index_path, e))?;
        let mut parsed: Self = serde_json::from_str(&raw).map_err(|e| {
            WmlError::json(format!("reading skin wardrobe '{}'", index_path.display()), e)
        })?;
        if parsed.schema_version == 0 {
            parsed.schema_version = SKINS_WARDROBE_SCHEMA_VERSION;
        }
        Ok(parsed)
    }

    pub fn save(&self, index_path: &Path) -> Result<()> {
        let mut copy = self.clone();
        copy.schema_version = SKINS_WARDROBE_SCHEMA_VERSION;
        let raw = serde_json::to_string_pretty(&copy)
            .map_err(|e| WmlError::json("serializing skin wardrobe", e))?;
        atomic_write_str(index_path, &raw)
    }
}

/// Validates PNG header signature, size cap, and official Minecraft skin dimensions (`64x64` or `64x32`).
/// Returns `(width, height)` when valid.
pub fn validate_skin_png_bytes(bytes: &[u8]) -> Result<(u32, u32)> {
    const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

    if bytes.is_empty() {
        return Err(WmlError::Config("Skin PNG file is empty.".into()));
    }
    if bytes.len() > MAX_SKIN_PNG_BYTES {
        return Err(WmlError::Config(format!(
            "Skin PNG exceeds maximum allowed size ({} bytes > {} bytes).",
            bytes.len(),
            MAX_SKIN_PNG_BYTES
        )));
    }
    if bytes.len() < 33 || &bytes[0..8] != PNG_SIG {
        return Err(WmlError::Config(
            "Invalid skin file: expected a valid PNG image.".into(),
        ));
    }

    let ihdr_len = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    if ihdr_len != 13 || &bytes[12..16] != b"IHDR" {
        return Err(WmlError::Config(
            "Invalid PNG header: missing standard IHDR chunk.".into(),
        ));
    }

    let width = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let height = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    if (width, height) != (64, 64) && (width, height) != (64, 32) {
        return Err(WmlError::Config(format!(
            "Unsupported skin dimensions {}x{}: official Minecraft skins must be 64x64 or 64x32 PNG.",
            width, height
        )));
    }

    Ok((width, height))
}

/// Lists saved skins in the local wardrobe (`data_dir/skins/skins.json`), filtering out missing files.
pub fn list_wardrobe_skins(skins_dir: &Path) -> Result<Vec<WardrobeSkinEntry>> {
    let index_path = skins_dir.join("skins.json");
    let wardrobe = SkinWardrobe::load(&index_path)?;
    let mut items: Vec<WardrobeSkinEntry> = wardrobe
        .skins
        .into_iter()
        .filter(|e| skins_dir.join(&e.file_name).is_file())
        .collect();
    items.sort_by(|a, b| b.created_at.cmp(&a.created_at));
    Ok(items)
}

/// Imports a local `.png` skin file into `data_dir/skins/`, validating PNG header and dimensions,
/// and atomically updating `skins.json`.
pub fn import_wardrobe_skin(
    skins_dir: &Path,
    src_png: &Path,
    name: Option<&str>,
    variant: SkinVariant,
) -> Result<WardrobeSkinEntry> {
    let bytes = fs::read(src_png).map_err(|e| WmlError::io_path(src_png, e))?;
    let default_name = src_png
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "Custom Skin".to_string());
    let display_name = name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or(default_name);
    import_wardrobe_skin_bytes(skins_dir, &bytes, &display_name, variant)
}

/// Imports raw PNG bytes into `data_dir/skins/` after validating dimensions (`64x64` or `64x32`).
pub fn import_wardrobe_skin_bytes(
    skins_dir: &Path,
    png_bytes: &[u8],
    name: &str,
    variant: SkinVariant,
) -> Result<WardrobeSkinEntry> {
    let (width, height) = validate_skin_png_bytes(png_bytes)?;
    fs::create_dir_all(skins_dir).map_err(|e| WmlError::io_path(skins_dir, e))?;

    let mut rnd = [0u8; 6];
    let _ = getrandom::getrandom(&mut rnd);
    let rand_hex: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
    let id = format!("skin-{}-{rand_hex}", Utc::now().timestamp_millis());
    let file_name = format!("{id}.png");
    let dest_png = skins_dir.join(&file_name);
    atomic_write_bytes(&dest_png, png_bytes)?;

    let clean_name = name.trim();
    let entry = WardrobeSkinEntry {
        id,
        name: if clean_name.is_empty() {
            "Custom Skin".to_string()
        } else {
            clean_name.to_string()
        },
        variant,
        file_name,
        width,
        height,
        created_at: Utc::now(),
    };

    let index_path = skins_dir.join("skins.json");
    let mut wardrobe = SkinWardrobe::load(&index_path)?;
    wardrobe.skins.push(entry.clone());
    wardrobe.save(&index_path)?;
    Ok(entry)
}

/// Removes a skin from the local wardrobe and deletes its `.png` file.
pub fn remove_wardrobe_skin(skins_dir: &Path, id: &str) -> Result<WardrobeSkinEntry> {
    let index_path = skins_dir.join("skins.json");
    let mut wardrobe = SkinWardrobe::load(&index_path)?;
    let pos = wardrobe
        .skins
        .iter()
        .position(|s| s.id == id)
        .ok_or_else(|| WmlError::Config(format!("Wardrobe skin '{id}' not found.")))?;
    let removed = wardrobe.skins.remove(pos);
    let file_path = skins_dir.join(&removed.file_name);
    if file_path.is_file() {
        let _ = fs::remove_file(&file_path);
    }
    wardrobe.save(&index_path)?;
    Ok(removed)
}

/// Reads a saved wardrobe skin `.png` and encodes it as a `data:image/png;base64,...` data URL
/// suitable for 2D pixel-art Canvas rendering in desktop frontends.
pub fn wardrobe_skin_data_url(skins_dir: &Path, entry: &WardrobeSkinEntry) -> Result<String> {
    let path = skins_dir.join(&entry.file_name);
    let bytes = fs::read(&path).map_err(|e| WmlError::io_path(&path, e))?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:image/png;base64,{b64}"))
}

// ── Official Minecraft Services API wire models ──────────────────────────────

#[derive(Debug, Deserialize)]
struct RawProfileResponse {
    id: String,
    name: String,
    #[serde(default)]
    skins: Vec<RawSkinEntry>,
    #[serde(default)]
    capes: Vec<RawCapeEntry>,
}

#[derive(Debug, Deserialize)]
struct RawSkinEntry {
    id: String,
    state: String,
    url: String,
    #[serde(default)]
    variant: String,
}

#[derive(Debug, Deserialize)]
struct RawCapeEntry {
    id: String,
    state: String,
    url: String,
    #[serde(default)]
    alias: String,
}

impl From<RawProfileResponse> for MinecraftSkinProfile {
    fn from(raw: RawProfileResponse) -> Self {
        let skins: Vec<RemoteSkinInfo> = raw
            .skins
            .into_iter()
            .map(|s| RemoteSkinInfo {
                id: s.id,
                state: s.state,
                url: s.url,
                variant: if s.variant.eq_ignore_ascii_case("slim") {
                    SkinVariant::Slim
                } else {
                    SkinVariant::Classic
                },
            })
            .collect();
        let active_skin = skins
            .iter()
            .find(|s| s.state.eq_ignore_ascii_case("active"))
            .cloned()
            .or_else(|| skins.first().cloned());

        let capes: Vec<RemoteCapeInfo> = raw
            .capes
            .into_iter()
            .map(|c| {
                let active = c.state.eq_ignore_ascii_case("active");
                RemoteCapeInfo {
                    id: c.id,
                    state: c.state,
                    url: c.url,
                    alias: c.alias,
                    active,
                }
            })
            .collect();

        Self {
            id: raw.id,
            name: raw.name,
            active_skin,
            skins,
            capes,
        }
    }
}

fn build_skin_client() -> Result<Client> {
    Client::builder()
        .user_agent(format!("wml/{}", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| WmlError::Network {
            url: "minecraft-services-client".into(),
            message: e.to_string(),
        })
}

/// Fetches the active player's official skin and cape profile from Minecraft Services.
pub async fn fetch_skin_profile(access_token: &str) -> Result<MinecraftSkinProfile> {
    fetch_skin_profile_with_base(MINECRAFT_SERVICES_BASE, access_token).await
}

pub(crate) async fn fetch_skin_profile_with_base(
    api_base: &str,
    access_token: &str,
) -> Result<MinecraftSkinProfile> {
    let client = build_skin_client()?;
    let url = format!("{}/minecraft/profile", api_base.trim_end_matches('/'));
    let resp = client
        .get(&url)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: url.clone(),
            message: e.to_string(),
        })?;
    if !resp.status().is_success() {
        return Err(WmlError::HttpStatus {
            url,
            status: resp.status().as_u16(),
        });
    }
    let raw: RawProfileResponse = resp
        .json()
        .await
        .map_err(|e| WmlError::Account(format!("Failed to parse Minecraft skin profile: {e}")))?;
    Ok(raw.into())
}

/// Validates a local PNG skin file (`64x64` or `64x32`) and uploads it via `multipart/form-data`
/// to `POST https://api.minecraftservices.com/minecraft/profile/skins`.
pub async fn upload_skin_file(
    access_token: &str,
    png_path: &Path,
    variant: SkinVariant,
) -> Result<MinecraftSkinProfile> {
    let bytes = fs::read(png_path).map_err(|e| WmlError::io_path(png_path, e))?;
    upload_skin_bytes(access_token, &bytes, variant).await
}

/// Validates raw PNG bytes (`64x64` or `64x32`) and uploads them to Minecraft Services.
pub async fn upload_skin_bytes(
    access_token: &str,
    png_bytes: &[u8],
    variant: SkinVariant,
) -> Result<MinecraftSkinProfile> {
    upload_skin_bytes_with_base(MINECRAFT_SERVICES_BASE, access_token, png_bytes, variant).await
}

pub(crate) async fn upload_skin_bytes_with_base(
    api_base: &str,
    access_token: &str,
    png_bytes: &[u8],
    variant: SkinVariant,
) -> Result<MinecraftSkinProfile> {
    validate_skin_png_bytes(png_bytes)?;

    let (boundary, body) = build_skin_multipart_body(variant, png_bytes);
    let client = build_skin_client()?;
    let url = format!(
        "{}/minecraft/profile/skins",
        api_base.trim_end_matches('/')
    );
    let resp = client
        .post(&url)
        .bearer_auth(access_token)
        .header(
            reqwest::header::CONTENT_TYPE,
            format!("multipart/form-data; boundary={boundary}"),
        )
        .body(body)
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: url.clone(),
            message: e.to_string(),
        })?;
    if !resp.status().is_success() {
        return Err(WmlError::HttpStatus {
            url,
            status: resp.status().as_u16(),
        });
    }
    let raw: RawProfileResponse = resp
        .json()
        .await
        .map_err(|e| WmlError::Account(format!("Failed to parse skin upload response: {e}")))?;
    Ok(raw.into())
}

/// Resets the active player's skin back to default via `DELETE /minecraft/profile/skins/active`.
pub async fn reset_skin(access_token: &str) -> Result<()> {
    reset_skin_with_base(MINECRAFT_SERVICES_BASE, access_token).await
}

pub(crate) async fn reset_skin_with_base(api_base: &str, access_token: &str) -> Result<()> {
    let client = build_skin_client()?;
    let url = format!(
        "{}/minecraft/profile/skins/active",
        api_base.trim_end_matches('/')
    );
    let resp = client
        .delete(&url)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: url.clone(),
            message: e.to_string(),
        })?;
    if !resp.status().is_success() {
        return Err(WmlError::HttpStatus {
            url,
            status: resp.status().as_u16(),
        });
    }
    Ok(())
}

/// Activates an owned official cape via `PUT /minecraft/profile/capes/active`.
pub async fn set_active_cape(access_token: &str, cape_id: &str) -> Result<MinecraftSkinProfile> {
    set_active_cape_with_base(MINECRAFT_SERVICES_BASE, access_token, cape_id).await
}

pub(crate) async fn set_active_cape_with_base(
    api_base: &str,
    access_token: &str,
    cape_id: &str,
) -> Result<MinecraftSkinProfile> {
    let trimmed = cape_id.trim();
    if trimmed.is_empty() {
        return Err(WmlError::Config("Cape ID cannot be empty.".into()));
    }
    let client = build_skin_client()?;
    let url = format!(
        "{}/minecraft/profile/capes/active",
        api_base.trim_end_matches('/')
    );
    let resp = client
        .put(&url)
        .bearer_auth(access_token)
        .json(&json!({ "capeId": trimmed }))
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: url.clone(),
            message: e.to_string(),
        })?;
    if !resp.status().is_success() {
        return Err(WmlError::HttpStatus {
            url,
            status: resp.status().as_u16(),
        });
    }
    let raw: RawProfileResponse = resp
        .json()
        .await
        .map_err(|e| WmlError::Account(format!("Failed to parse cape update response: {e}")))?;
    Ok(raw.into())
}

/// Hides the active cape via `DELETE /minecraft/profile/capes/active`.
pub async fn hide_active_cape(access_token: &str) -> Result<MinecraftSkinProfile> {
    hide_active_cape_with_base(MINECRAFT_SERVICES_BASE, access_token).await
}

pub(crate) async fn hide_active_cape_with_base(
    api_base: &str,
    access_token: &str,
) -> Result<MinecraftSkinProfile> {
    let client = build_skin_client()?;
    let url = format!(
        "{}/minecraft/profile/capes/active",
        api_base.trim_end_matches('/')
    );
    let resp = client
        .delete(&url)
        .bearer_auth(access_token)
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: url.clone(),
            message: e.to_string(),
        })?;
    if !resp.status().is_success() {
        return Err(WmlError::HttpStatus {
            url,
            status: resp.status().as_u16(),
        });
    }
    let raw: RawProfileResponse = resp
        .json()
        .await
        .map_err(|e| WmlError::Account(format!("Failed to parse cape hide response: {e}")))?;
    Ok(raw.into())
}

/// Fetches a player's public skin & active cape purely from their Minecraft UUID via
/// the official unauthenticated Mojang SessionServer (`/session/minecraft/profile/{uuid}`).
///
/// Works even when the local OAuth2 access token has expired or no Client ID is configured.
pub async fn fetch_public_skin_profile_by_uuid(uuid: &str) -> Result<MinecraftSkinProfile> {
    fetch_public_skin_profile_by_uuid_with_base(MOJANG_SESSION_SERVER_BASE, uuid).await
}

#[derive(Debug, Deserialize)]
struct SessionProfileResponse {
    id: String,
    name: String,
    #[serde(default)]
    properties: Vec<SessionProfileProperty>,
}

#[derive(Debug, Deserialize)]
struct SessionProfileProperty {
    name: String,
    value: String,
}

#[derive(Debug, Deserialize)]
struct DecodedTexturesPayload {
    #[serde(default)]
    textures: DecodedTexturesMap,
}

#[derive(Debug, Default, Deserialize)]
struct DecodedTexturesMap {
    #[serde(rename = "SKIN")]
    skin: Option<DecodedSkinTexture>,
    #[serde(rename = "CAPE")]
    cape: Option<DecodedCapeTexture>,
}

#[derive(Debug, Deserialize)]
struct DecodedSkinTexture {
    url: String,
    #[serde(default)]
    metadata: Option<DecodedSkinMeta>,
}

#[derive(Debug, Deserialize)]
struct DecodedSkinMeta {
    #[serde(default)]
    model: Option<String>,
}

#[derive(Debug, Deserialize)]
struct DecodedCapeTexture {
    url: String,
}

pub(crate) async fn fetch_public_skin_profile_by_uuid_with_base(
    session_base: &str,
    uuid: &str,
) -> Result<MinecraftSkinProfile> {
    let clean_uuid: String = uuid.chars().filter(|c| *c != '-').collect();
    if clean_uuid.is_empty() {
        return Err(WmlError::Account("Player UUID is empty.".into()));
    }
    let client = build_skin_client()?;
    let url = format!(
        "{}/session/minecraft/profile/{clean_uuid}",
        session_base.trim_end_matches('/')
    );
    let resp = client
        .get(&url)
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: url.clone(),
            message: e.to_string(),
        })?;
    if !resp.status().is_success() {
        return Err(WmlError::HttpStatus {
            url,
            status: resp.status().as_u16(),
        });
    }
    let raw: SessionProfileResponse = resp
        .json()
        .await
        .map_err(|e| WmlError::Account(format!("Failed to parse session profile: {e}")))?;

    let mut active_skin = None;
    let mut capes = Vec::new();
    if let Some(prop) = raw.properties.iter().find(|p| p.name == "textures") {
        if let Ok(decoded_bytes) = base64::engine::general_purpose::STANDARD.decode(prop.value.trim()) {
            if let Ok(payload) = serde_json::from_slice::<DecodedTexturesPayload>(&decoded_bytes) {
                if let Some(skin) = payload.textures.skin {
                    let variant = match skin
                        .metadata
                        .and_then(|m| m.model)
                        .as_deref()
                        .map(|s| s.to_ascii_lowercase())
                        .as_deref()
                    {
                        Some("slim") => SkinVariant::Slim,
                        _ => SkinVariant::Classic,
                    };
                    active_skin = Some(RemoteSkinInfo {
                        id: "session-active".to_string(),
                        state: "ACTIVE".to_string(),
                        url: normalize_texture_url(&skin.url),
                        variant,
                    });
                }
                if let Some(cape) = payload.textures.cape {
                    capes.push(RemoteCapeInfo {
                        id: "session-cape".to_string(),
                        state: "ACTIVE".to_string(),
                        url: normalize_texture_url(&cape.url),
                        alias: "Equipped Cape".to_string(),
                        active: true,
                    });
                }
            }
        }
    }

    let skins = active_skin.iter().cloned().collect();
    Ok(MinecraftSkinProfile {
        id: raw.id,
        name: raw.name,
        active_skin,
        skins,
        capes,
    })
}

fn normalize_texture_url(url: &str) -> String {
    if let Some(rest) = url.strip_prefix("http://textures.minecraft.net/") {
        format!("https://textures.minecraft.net/{rest}")
    } else {
        url.to_string()
    }
}

/// Fetches a remote image URL (such as an official Mojang skin/cape texture) and encodes it
/// as a `data:image/png;base64,...` data URL so 2D Canvas previews never hit WebView CORS blocks.
pub async fn fetch_texture_data_url(texture_url: &str) -> Result<String> {
    let normalized = normalize_texture_url(texture_url);
    let client = build_skin_client()?;
    let resp = client
        .get(&normalized)
        .send()
        .await
        .map_err(|e| WmlError::Network {
            url: normalized.clone(),
            message: e.to_string(),
        })?;
    if !resp.status().is_success() {
        return Err(WmlError::HttpStatus {
            url: normalized,
            status: resp.status().as_u16(),
        });
    }
    let bytes = resp.bytes().await.map_err(|e| WmlError::Network {
        url: normalized,
        message: e.to_string(),
    })?;
    let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(format!("data:image/png;base64,{b64}"))
}

fn build_skin_multipart_body(variant: SkinVariant, png_bytes: &[u8]) -> (String, Vec<u8>) {
    let mut rnd = [0u8; 8];
    let _ = getrandom::getrandom(&mut rnd);
    let hex: String = rnd.iter().map(|b| format!("{b:02x}")).collect();
    let boundary = format!("----WmlSkinBoundary{hex}");

    let mut body = Vec::with_capacity(png_bytes.len() + 256);
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Disposition: form-data; name=\"variant\"\r\n\r\n");
    body.extend_from_slice(variant.as_str().as_bytes());
    body.extend_from_slice(b"\r\n");

    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(
        b"Content-Disposition: form-data; name=\"file\"; filename=\"skin.png\"\r\n",
    );
    body.extend_from_slice(b"Content-Type: image/png\r\n\r\n");
    body.extend_from_slice(png_bytes);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    (boundary, body)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn make_minimal_png(width: u32, height: u32) -> Vec<u8> {
        let mut buf = Vec::new();
        buf.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        buf.extend_from_slice(&13u32.to_be_bytes());
        buf.extend_from_slice(b"IHDR");
        buf.extend_from_slice(&width.to_be_bytes());
        buf.extend_from_slice(&height.to_be_bytes());
        buf.extend_from_slice(&[8, 6, 0, 0, 0]); // bit depth, RGBA, etc.
        buf.extend_from_slice(&[0, 0, 0, 0]); // dummy CRC
        buf.extend_from_slice(&0u32.to_be_bytes());
        buf.extend_from_slice(b"IEND");
        buf.extend_from_slice(&[0, 0, 0, 0]);
        buf
    }

    #[test]
    fn validates_skin_png_dimensions_and_rejects_invalid_files() {
        let ok_64x64 = make_minimal_png(64, 64);
        assert_eq!(validate_skin_png_bytes(&ok_64x64).unwrap(), (64, 64));

        let ok_64x32 = make_minimal_png(64, 32);
        assert_eq!(validate_skin_png_bytes(&ok_64x32).unwrap(), (64, 32));

        let bad_128 = make_minimal_png(128, 128);
        assert!(validate_skin_png_bytes(&bad_128).is_err());

        assert!(validate_skin_png_bytes(b"not a png file").is_err());
        assert!(validate_skin_png_bytes(&[]).is_err());

        let too_big = vec![0u8; MAX_SKIN_PNG_BYTES + 1];
        assert!(validate_skin_png_bytes(&too_big).is_err());
    }

    #[test]
    fn skin_wardrobe_imports_lists_encodes_and_removes_atomically() {
        let tmp = tempfile::tempdir().unwrap();
        let skins_dir = tmp.path().join("skins");
        let src_png = tmp.path().join("alex_custom.png");
        fs::write(&src_png, make_minimal_png(64, 64)).unwrap();

        let entry = import_wardrobe_skin(&skins_dir, &src_png, None, SkinVariant::Slim).unwrap();
        assert_eq!(entry.name, "alex_custom");
        assert_eq!(entry.variant, SkinVariant::Slim);
        assert_eq!((entry.width, entry.height), (64, 64));
        assert!(skins_dir.join(&entry.file_name).is_file());
        assert!(skins_dir.join("skins.json").is_file());

        let list = list_wardrobe_skins(&skins_dir).unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, entry.id);

        let data_url = wardrobe_skin_data_url(&skins_dir, &entry).unwrap();
        assert!(data_url.starts_with("data:image/png;base64,"));

        let removed = remove_wardrobe_skin(&skins_dir, &entry.id).unwrap();
        assert_eq!(removed.id, entry.id);
        assert!(!skins_dir.join(&entry.file_name).exists());
        assert!(list_wardrobe_skins(&skins_dir).unwrap().is_empty());
    }

    #[tokio::test]
    async fn minecraft_services_skin_and_cape_endpoints_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind mock mc services");
        let addr = listener.local_addr().unwrap();

        let sample_profile = serde_json::json!({
            "id": "0123456789abcdef0123456789abcdef",
            "name": "Whiterely",
            "skins": [
                {
                    "id": "skin-1",
                    "state": "ACTIVE",
                    "url": "https://textures.minecraft.net/texture/demo",
                    "variant": "SLIM"
                }
            ],
            "capes": [
                {
                    "id": "cape-1",
                    "state": "ACTIVE",
                    "url": "https://textures.minecraft.net/texture/cape1",
                    "alias": "Migrator"
                },
                {
                    "id": "cape-2",
                    "state": "INACTIVE",
                    "url": "https://textures.minecraft.net/texture/cape2",
                    "alias": "Cherry Blossom"
                }
            ]
        })
        .to_string();

        let profile_for_srv = sample_profile.clone();
        let server = std::thread::spawn(move || {
            for expected_req in [
                "GET /minecraft/profile ",
                "POST /minecraft/profile/skins ",
                "DELETE /minecraft/profile/skins/active ",
                "PUT /minecraft/profile/capes/active ",
                "DELETE /minecraft/profile/capes/active ",
            ] {
                let (mut stream, _) = listener.accept().expect("accept");
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                assert!(
                    req.starts_with(expected_req),
                    "expected '{expected_req}', got:\n{req}"
                );
                assert!(
                    req.contains("authorization: Bearer test-token")
                        || req.contains("Authorization: Bearer test-token"),
                    "missing bearer auth"
                );
                if expected_req.starts_with("POST") {
                    assert!(req.contains("multipart/form-data; boundary=----WmlSkinBoundary"));
                    assert!(req.contains("name=\"variant\""));
                    assert!(req.contains("slim"));
                }

                let resp = if expected_req.starts_with("DELETE /minecraft/profile/skins/active") {
                    "HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_string()
                } else {
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        profile_for_srv.len(),
                        profile_for_srv
                    )
                };
                stream.write_all(resp.as_bytes()).unwrap();
                stream.flush().unwrap();
            }
        });

        let base = format!("http://{addr}");
        let prof = fetch_skin_profile_with_base(&base, "test-token")
            .await
            .expect("fetch profile");
        assert_eq!(prof.name, "Whiterely");
        assert_eq!(prof.active_skin.as_ref().unwrap().variant, SkinVariant::Slim);
        assert_eq!(prof.capes.len(), 2);
        assert!(prof.capes[0].active);
        assert!(!prof.capes[1].active);

        let uploaded =
            upload_skin_bytes_with_base(&base, "test-token", &make_minimal_png(64, 64), SkinVariant::Slim)
                .await
                .expect("upload skin");
        assert_eq!(uploaded.id, prof.id);

        reset_skin_with_base(&base, "test-token")
            .await
            .expect("reset skin");

        let caped = set_active_cape_with_base(&base, "test-token", "cape-1")
            .await
            .expect("set cape");
        assert_eq!(caped.capes[0].alias, "Migrator");

        let hidden = hide_active_cape_with_base(&base, "test-token")
            .await
            .expect("hide cape");
        assert_eq!(hidden.id, prof.id);

        server.join().unwrap();
    }

    #[tokio::test]
    async fn sessionserver_uuid_public_skin_profile_decodes_base64_textures() {
        let textures_json = json!({
            "textures": {
                "SKIN": {
                    "url": "http://textures.minecraft.net/texture/abcd1234",
                    "metadata": { "model": "slim" }
                },
                "CAPE": {
                    "url": "http://textures.minecraft.net/texture/cape9999"
                }
            }
        })
        .to_string();
        let encoded = base64::engine::general_purpose::STANDARD.encode(textures_json.as_bytes());
        let body = json!({
            "id": "0123456789abcdef0123456789abcdef",
            "name": "Whiterely",
            "properties": [
                { "name": "textures", "value": encoded }
            ]
        })
        .to_string();

        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 4096];
            let _ = stream.read(&mut buf);
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).unwrap();
            stream.flush().unwrap();
        });

        let base = format!("http://{addr}");
        let prof = fetch_public_skin_profile_by_uuid_with_base(
            &base,
            "01234567-89ab-cdef-0123-456789abcdef",
        )
        .await
        .expect("fetch public session profile");

        assert_eq!(prof.name, "Whiterely");
        let skin = prof.active_skin.expect("active skin decoded");
        assert_eq!(skin.variant, SkinVariant::Slim);
        assert_eq!(skin.url, "https://textures.minecraft.net/texture/abcd1234");
        assert_eq!(prof.capes.len(), 1);
        assert_eq!(
            prof.capes[0].url,
            "https://textures.minecraft.net/texture/cape9999"
        );
        server.join().unwrap();
    }
}

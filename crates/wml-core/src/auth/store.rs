use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{ChaCha20Poly1305, Key, Nonce};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use tracing::{debug, warn};

use crate::auth::Account;
use crate::config::atomic::{atomic_write_secret_bytes, ensure_secret_dir};
use crate::error::{Result, WmlError};

const KEYRING_SERVICE: &str = "wml";
const ACCOUNTS_SCHEMA_VERSION: u32 = 1;
const VAULT_SCHEMA_VERSION: u32 = 1;

fn default_schema_version() -> u32 {
    ACCOUNTS_SCHEMA_VERSION
}

/// Indicates where an account's sensitive OAuth/MC tokens are stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CredentialBackend {
    /// OS native credential manager (Windows Credential Manager / macOS Keychain / Linux Secret Service).
    Keyring,
    /// Pure-Rust ChaCha20-Poly1305 AEAD encrypted vault in `secrets_dir/credentials.enc`.
    EncryptedFile,
}

impl std::fmt::Display for CredentialBackend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Keyring => write!(f, "keyring"),
            Self::EncryptedFile => write!(f, "encrypted_file"),
        }
    }
}

/// Non-sensitive account index entry stored in `secrets_dir/accounts.json`.
/// Never contains `access_token` or `refresh_token`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccountSummary {
    pub username: String,
    pub uuid: String,
    pub expires_at: DateTime<Utc>,
    pub ownership_verified: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub xuid: Option<String>,
    pub storage: CredentialBackend,
}

impl AccountSummary {
    pub fn is_not_expired(&self) -> bool {
        self.ownership_verified
            && !self.uuid.trim().is_empty()
            && self.expires_at > Utc::now() + chrono::Duration::seconds(60)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
struct AccountIndexFile {
    #[serde(default = "default_schema_version")]
    schema_version: u32,
    accounts: Vec<AccountSummary>,
    #[serde(default)]
    fallback_notice_shown: bool,
}

impl Default for AccountIndexFile {
    fn default() -> Self {
        Self {
            schema_version: ACCOUNTS_SCHEMA_VERSION,
            accounts: Vec::new(),
            fallback_notice_shown: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SecretTokenPair {
    access_token: String,
    refresh_token: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct EncryptedVaultPayload {
    tokens: BTreeMap<String, SecretTokenPair>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EncryptedVaultEnvelope {
    version: u32,
    algorithm: String,
    nonce: String,
    ciphertext: String,
}

/// Result returned when saving an account to [`AccountStore`].
#[derive(Debug, Clone)]
pub struct SaveAccountOutcome {
    pub backend: CredentialBackend,
    /// Non-empty the first time WML falls back from OS keyring to the local encrypted vault.
    pub first_fallback_notice: Option<String>,
}

/// Secure, isolated account & credential store backed by OS keyring with pure-Rust AEAD fallback.
///
/// All files live exclusively under `secrets_dir` (OS user-private directory, never inside game dirs).
#[derive(Debug, Clone)]
pub struct AccountStore {
    secrets_dir: PathBuf,
    prefer_keyring: bool,
}

impl AccountStore {
    pub fn new(secrets_dir: PathBuf, prefer_keyring: bool) -> Self {
        Self {
            secrets_dir,
            prefer_keyring,
        }
    }

    /// Creates a store restricted to the local encrypted AEAD vault (useful for headless Linux or tests).
    pub fn encrypted_file_only(secrets_dir: PathBuf) -> Self {
        Self {
            secrets_dir,
            prefer_keyring: false,
        }
    }

    pub fn secrets_dir(&self) -> &Path {
        &self.secrets_dir
    }

    fn index_path(&self) -> PathBuf {
        self.secrets_dir.join("accounts.json")
    }

    fn vault_path(&self) -> PathBuf {
        self.secrets_dir.join("credentials.enc")
    }

    fn key_path(&self) -> PathBuf {
        self.secrets_dir.join("vault.key")
    }

    /// Lists non-sensitive summaries of all verified saved accounts.
    pub fn list_summaries(&self) -> Result<Vec<AccountSummary>> {
        let index = self.load_index()?;
        Ok(index
            .accounts
            .into_iter()
            .filter(|a| a.ownership_verified && !a.uuid.trim().is_empty())
            .collect())
    }

    /// Saves a verified official account, storing tokens in OS keyring first and falling back
    /// to ChaCha20-Poly1305 encrypted `credentials.enc` when keyring is unavailable.
    pub fn save_account(&self, account: &Account) -> Result<SaveAccountOutcome> {
        if !account.ownership_verified
            || account.access_token.trim().is_empty()
            || account.access_token == "0"
            || account.refresh_token.trim().is_empty()
            || account.uuid.trim().is_empty()
        {
            return Err(WmlError::AuthenticationRequired);
        }

        ensure_secret_dir(&self.secrets_dir)?;
        let mut index = self.load_index()?;

        let token_pair = SecretTokenPair {
            access_token: account.access_token.clone(),
            refresh_token: account.refresh_token.clone(),
        };

        let (backend, fallback_reason) = if self.prefer_keyring {
            match store_tokens_in_keyring(&account.uuid, &token_pair) {
                Ok(()) => {
                    // Clean up any stale fallback entry for this UUID if present.
                    let _ = self.remove_from_encrypted_vault(&account.uuid);
                    (CredentialBackend::Keyring, None)
                }
                Err(reason) => {
                    warn!(%reason, "OS keyring unavailable; falling back to AEAD encrypted vault");
                    self.store_in_encrypted_vault(&account.uuid, &token_pair)?;
                    (CredentialBackend::EncryptedFile, Some(reason))
                }
            }
        } else {
            self.store_in_encrypted_vault(&account.uuid, &token_pair)?;
            (CredentialBackend::EncryptedFile, None)
        };

        let summary = AccountSummary {
            username: account.username.clone(),
            uuid: account.uuid.clone(),
            expires_at: account.expires_at,
            ownership_verified: account.ownership_verified,
            xuid: account.xuid.clone(),
            storage: backend,
        };

        if let Some(existing) = index
            .accounts
            .iter_mut()
            .find(|a| a.uuid == account.uuid || a.username == account.username)
        {
            *existing = summary;
        } else {
            index.accounts.push(summary);
        }

        let mut first_fallback_notice = None;
        if backend == CredentialBackend::EncryptedFile
            && fallback_reason.is_some()
            && !index.fallback_notice_shown
        {
            index.fallback_notice_shown = true;
            first_fallback_notice = Some(if crate::i18n::is_zh() {
                format!(
                    "系统凭据库不可用，已自动降级为 ChaCha20-Poly1305 加密文件存储（{}），不会明文保存任何令牌。",
                    self.vault_path().display()
                )
            } else {
                format!(
                    "System keyring is unavailable; credentials are encrypted with ChaCha20-Poly1305 at '{}' (never stored in plaintext).",
                    self.vault_path().display()
                )
            });
        }

        self.save_index(&index)?;

        Ok(SaveAccountOutcome {
            backend,
            first_fallback_notice,
        })
    }

    /// Resolves and loads the active verified account including its secret tokens.
    pub fn active_account(&self, selected_username: Option<&str>) -> Result<Account> {
        let index = self.load_index()?;
        let summary = selected_username
            .and_then(|sel| {
                index
                    .accounts
                    .iter()
                    .find(|a| a.username == sel && a.ownership_verified)
            })
            .or_else(|| index.accounts.iter().find(|a| a.ownership_verified))
            .ok_or(WmlError::AuthenticationRequired)?;

        self.load_by_summary(summary)
    }

    /// Loads a specific account by username or UUID including its secret tokens.
    pub fn load_account(&self, username_or_uuid: &str) -> Result<Account> {
        let index = self.load_index()?;
        let summary = index
            .accounts
            .iter()
            .find(|a| a.username == username_or_uuid || a.uuid == username_or_uuid)
            .ok_or_else(|| {
                WmlError::Account(format!("Authenticated account '{username_or_uuid}' not found"))
            })?;
        self.load_by_summary(summary)
    }

    /// Removes an account from both the metadata index and its secret backend (keyring & vault).
    pub fn remove_account(&self, username_or_uuid: &str) -> Result<Option<AccountSummary>> {
        let mut index = self.load_index()?;
        let pos = index
            .accounts
            .iter()
            .position(|a| a.username == username_or_uuid || a.uuid == username_or_uuid);
        let Some(idx) = pos else {
            return Ok(None);
        };
        let removed = index.accounts.remove(idx);

        if self.prefer_keyring || removed.storage == CredentialBackend::Keyring {
            let _ = delete_tokens_from_keyring(&removed.uuid);
        }
        let _ = self.remove_from_encrypted_vault(&removed.uuid);
        self.save_index(&index)?;

        Ok(Some(removed))
    }

    fn load_by_summary(&self, summary: &AccountSummary) -> Result<Account> {
        let pair = match summary.storage {
            CredentialBackend::Keyring => {
                if self.prefer_keyring {
                    match load_tokens_from_keyring(&summary.uuid) {
                        Ok(p) => p,
                        Err(_) => self.load_from_encrypted_vault(&summary.uuid)?,
                    }
                } else {
                    self.load_from_encrypted_vault(&summary.uuid)?
                }
            }
            CredentialBackend::EncryptedFile => self.load_from_encrypted_vault(&summary.uuid)?,
        };

        if pair.access_token.trim().is_empty()
            || pair.access_token == "0"
            || pair.refresh_token.trim().is_empty()
        {
            return Err(WmlError::AuthenticationRequired);
        }

        Ok(Account {
            username: summary.username.clone(),
            uuid: summary.uuid.clone(),
            access_token: pair.access_token,
            refresh_token: pair.refresh_token,
            expires_at: summary.expires_at,
            ownership_verified: summary.ownership_verified,
            xuid: summary.xuid.clone(),
        })
    }

    fn load_index(&self) -> Result<AccountIndexFile> {
        let path = self.index_path();
        if !path.exists() {
            return Ok(AccountIndexFile::default());
        }
        let content = fs::read_to_string(&path).map_err(|e| WmlError::io_path(&path, e))?;
        let mut idx: AccountIndexFile = serde_json::from_str(&content).map_err(|e| {
            WmlError::json(format!("reading account index '{}'", path.display()), e)
        })?;
        idx.accounts
            .retain(|a| a.ownership_verified && !a.uuid.trim().is_empty());
        Ok(idx)
    }

    fn save_index(&self, index: &AccountIndexFile) -> Result<()> {
        let mut copy = index.clone();
        copy.schema_version = ACCOUNTS_SCHEMA_VERSION;
        let data = serde_json::to_vec_pretty(&copy)
            .map_err(|e| WmlError::json("serializing account index", e))?;
        atomic_write_secret_bytes(&self.index_path(), &data)
    }

    fn store_in_encrypted_vault(&self, uuid: &str, pair: &SecretTokenPair) -> Result<()> {
        let key_bytes = self.load_or_create_vault_key()?;
        let mut payload = self.read_vault_payload(&key_bytes)?;
        payload.tokens.insert(uuid.to_string(), pair.clone());
        self.write_vault_payload(&key_bytes, &payload)
    }

    fn load_from_encrypted_vault(&self, uuid: &str) -> Result<SecretTokenPair> {
        let key_bytes = self.load_existing_vault_key()?;
        let payload = self.read_vault_payload(&key_bytes)?;
        payload
            .tokens
            .get(uuid)
            .cloned()
            .ok_or(WmlError::AuthenticationRequired)
    }

    fn remove_from_encrypted_vault(&self, uuid: &str) -> Result<()> {
        if !self.vault_path().exists() || !self.key_path().exists() {
            return Ok(());
        }
        let key_bytes = self.load_existing_vault_key()?;
        let mut payload = self.read_vault_payload(&key_bytes)?;
        if payload.tokens.remove(uuid).is_some() {
            self.write_vault_payload(&key_bytes, &payload)?;
        }
        Ok(())
    }

    fn read_vault_payload(&self, key_bytes: &[u8; 32]) -> Result<EncryptedVaultPayload> {
        let path = self.vault_path();
        if !path.exists() {
            return Ok(EncryptedVaultPayload::default());
        }
        let raw = fs::read_to_string(&path).map_err(|e| WmlError::io_path(&path, e))?;
        let env: EncryptedVaultEnvelope = serde_json::from_str(&raw).map_err(|e| {
            WmlError::json(format!("parsing encrypted vault '{}'", path.display()), e)
        })?;
        let nonce_bytes = BASE64
            .decode(env.nonce.trim())
            .map_err(|e| WmlError::Account(format!("Corrupted encrypted vault nonce: {e}")))?;
        if nonce_bytes.len() != 12 {
            return Err(WmlError::Account(
                "Corrupted encrypted vault: invalid nonce length".into(),
            ));
        }
        let ciphertext = BASE64
            .decode(env.ciphertext.trim())
            .map_err(|e| WmlError::Account(format!("Corrupted encrypted vault ciphertext: {e}")))?;

        let cipher = ChaCha20Poly1305::new(Key::from_slice(key_bytes));
        let plaintext = cipher
            .decrypt(Nonce::from_slice(&nonce_bytes), ciphertext.as_ref())
            .map_err(|_| {
                WmlError::Account(
                    "Failed to decrypt credentials vault; re-authenticate with `wml acc login`"
                        .into(),
                )
            })?;

        serde_json::from_slice(&plaintext)
            .map_err(|e| WmlError::json("parsing decrypted vault payload", e))
    }

    fn write_vault_payload(
        &self,
        key_bytes: &[u8; 32],
        payload: &EncryptedVaultPayload,
    ) -> Result<()> {
        let plaintext = serde_json::to_vec(payload)
            .map_err(|e| WmlError::json("serializing credentials vault", e))?;
        let mut nonce_bytes = [0u8; 12];
        getrandom::getrandom(&mut nonce_bytes)
            .map_err(|e| WmlError::Account(format!("CSPRNG failed generating nonce: {e}")))?;

        let cipher = ChaCha20Poly1305::new(Key::from_slice(key_bytes));
        let ciphertext = cipher
            .encrypt(Nonce::from_slice(&nonce_bytes), plaintext.as_ref())
            .map_err(|_| WmlError::Account("AEAD encryption of credentials vault failed".into()))?;

        let envelope = EncryptedVaultEnvelope {
            version: VAULT_SCHEMA_VERSION,
            algorithm: "chacha20poly1305".to_string(),
            nonce: BASE64.encode(nonce_bytes),
            ciphertext: BASE64.encode(ciphertext),
        };
        let encoded = serde_json::to_vec_pretty(&envelope)
            .map_err(|e| WmlError::json("serializing encrypted vault envelope", e))?;
        atomic_write_secret_bytes(&self.vault_path(), &encoded)
    }

    fn load_or_create_vault_key(&self) -> Result<[u8; 32]> {
        if self.key_path().exists() {
            return self.load_existing_vault_key();
        }
        let mut key = [0u8; 32];
        getrandom::getrandom(&mut key)
            .map_err(|e| WmlError::Account(format!("CSPRNG failed generating vault key: {e}")))?;

        let stored = protect_master_key(&key)?;
        atomic_write_secret_bytes(&self.key_path(), &stored)?;
        Ok(key)
    }

    fn load_existing_vault_key(&self) -> Result<[u8; 32]> {
        let path = self.key_path();
        if !path.exists() {
            return Err(WmlError::AuthenticationRequired);
        }
        let raw = fs::read(&path).map_err(|e| WmlError::io_path(&path, e))?;
        unprotect_master_key(&raw)
    }
}

fn keyring_entry_user(uuid: &str) -> String {
    format!("account:{uuid}")
}

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
fn store_tokens_in_keyring(uuid: &str, pair: &SecretTokenPair) -> std::result::Result<(), String> {
    let entry =
        keyring::Entry::new(KEYRING_SERVICE, &keyring_entry_user(uuid)).map_err(|e| e.to_string())?;
    let serialized = serde_json::to_string(pair).map_err(|e| e.to_string())?;
    entry.set_password(&serialized).map_err(|e| e.to_string())?;
    // Verify round-trip readback so broken/stubbed keyring backends immediately trigger safe fallback.
    let check = entry.get_password().map_err(|e| e.to_string())?;
    if check != serialized {
        return Err("keyring readback verification failed".into());
    }
    debug!(uuid, "stored account tokens in OS keyring");
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn store_tokens_in_keyring(
    _uuid: &str,
    _pair: &SecretTokenPair,
) -> std::result::Result<(), String> {
    Err("OS keyring backend not available on this platform".into())
}

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
fn load_tokens_from_keyring(uuid: &str) -> Result<SecretTokenPair> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, &keyring_entry_user(uuid))
        .map_err(|e| WmlError::Account(format!("OS keyring lookup failed: {e}")))?;
    let raw = entry
        .get_password()
        .map_err(|e| WmlError::Account(format!("OS keyring read failed: {e}")))?;
    serde_json::from_str(&raw).map_err(|e| WmlError::json("parsing keyring token payload", e))
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn load_tokens_from_keyring(_uuid: &str) -> Result<SecretTokenPair> {
    Err(WmlError::AuthenticationRequired)
}

#[cfg(any(target_os = "windows", target_os = "macos", target_os = "linux"))]
fn delete_tokens_from_keyring(uuid: &str) -> Result<()> {
    let entry = keyring::Entry::new(KEYRING_SERVICE, &keyring_entry_user(uuid))
        .map_err(|e| WmlError::Account(format!("OS keyring init failed: {e}")))?;
    let _ = entry.delete_credential();
    Ok(())
}

#[cfg(not(any(target_os = "windows", target_os = "macos", target_os = "linux")))]
fn delete_tokens_from_keyring(_uuid: &str) -> Result<()> {
    Ok(())
}

#[cfg(target_os = "windows")]
fn protect_master_key(key: &[u8; 32]) -> Result<Vec<u8>> {
    match windows_dpapi::protect(key) {
        Ok(protected) => {
            let mut out = Vec::with_capacity(5 + protected.len());
            out.extend_from_slice(b"DPAPI");
            out.extend_from_slice(&protected);
            Ok(out)
        }
        Err(e) => Err(WmlError::Account(format!(
            "Windows DPAPI failed to protect vault master key: {e}"
        ))),
    }
}

#[cfg(target_os = "windows")]
fn unprotect_master_key(stored: &[u8]) -> Result<[u8; 32]> {
    let blob = stored.strip_prefix(b"DPAPI").ok_or_else(|| {
        WmlError::Account("Vault master key format is invalid or corrupted".into())
    })?;
    let raw = windows_dpapi::unprotect(blob).map_err(|e| {
        WmlError::Account(format!(
            "Windows DPAPI failed to unprotect vault master key: {e}"
        ))
    })?;
    raw.try_into()
        .map_err(|_| WmlError::Account("Invalid vault master key length".into()))
}

#[cfg(not(target_os = "windows"))]
fn protect_master_key(key: &[u8; 32]) -> Result<Vec<u8>> {
    // On Unix, vault.key is stored exclusively in 0700 secrets_dir with 0600 file permissions.
    let mut out = Vec::with_capacity(4 + 32);
    out.extend_from_slice(b"KEY1");
    out.extend_from_slice(key);
    Ok(out)
}

#[cfg(not(target_os = "windows"))]
fn unprotect_master_key(stored: &[u8]) -> Result<[u8; 32]> {
    let raw = stored
        .strip_prefix(b"KEY1")
        .ok_or_else(|| WmlError::Account("Vault master key format is invalid".into()))?;
    raw.try_into()
        .map_err(|_| WmlError::Account("Invalid vault master key length".into()))
}

#[cfg(target_os = "windows")]
mod windows_dpapi {
    use std::ptr;

    #[repr(C)]
    struct DataBlob {
        cb_data: u32,
        pb_data: *mut u8,
    }

    const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x1;

    #[link(name = "crypt32")]
    extern "system" {
        fn CryptProtectData(
            p_data_in: *const DataBlob,
            sz_data_descr: *const u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut core::ffi::c_void,
            p_prompt_struct: *mut core::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;

        fn CryptUnprotectData(
            p_data_in: *const DataBlob,
            ppsz_data_descr: *mut *mut u16,
            p_optional_entropy: *const DataBlob,
            pv_reserved: *mut core::ffi::c_void,
            p_prompt_struct: *mut core::ffi::c_void,
            dw_flags: u32,
            p_data_out: *mut DataBlob,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn LocalFree(h_mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    }

    pub fn protect(data: &[u8]) -> std::result::Result<Vec<u8>, String> {
        let mut input_buf = data.to_vec();
        let in_blob = DataBlob {
            cb_data: input_buf.len() as u32,
            pb_data: input_buf.as_mut_ptr(),
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };

        // SAFETY: Valid pointers to input/output DATA_BLOB structs; output buffer freed via LocalFree.
        let ok = unsafe {
            CryptProtectData(
                &in_blob,
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }

        let result = unsafe {
            std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec()
        };
        unsafe {
            LocalFree(out_blob.pb_data as *mut core::ffi::c_void);
        }
        Ok(result)
    }

    pub fn unprotect(data: &[u8]) -> std::result::Result<Vec<u8>, String> {
        let mut input_buf = data.to_vec();
        let in_blob = DataBlob {
            cb_data: input_buf.len() as u32,
            pb_data: input_buf.as_mut_ptr(),
        };
        let mut out_blob = DataBlob {
            cb_data: 0,
            pb_data: ptr::null_mut(),
        };

        // SAFETY: Valid pointers to input/output DATA_BLOB structs; output buffer freed via LocalFree.
        let ok = unsafe {
            CryptUnprotectData(
                &in_blob,
                ptr::null_mut(),
                ptr::null(),
                ptr::null_mut(),
                ptr::null_mut(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut out_blob,
            )
        };
        if ok == 0 || out_blob.pb_data.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }

        let result = unsafe {
            std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize).to_vec()
        };
        unsafe {
            LocalFree(out_blob.pb_data as *mut core::ffi::c_void);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_account() -> Account {
        Account {
            username: "Steve".into(),
            uuid: "069a79f444e94726a5befca90e38aaf5".into(),
            access_token: "eyJhbGciOiJSUzI1NiJ9.supersecret.access.jwt".into(),
            refresh_token: "M.R3_BAY.supersecret.refresh.token".into(),
            expires_at: Utc::now() + chrono::Duration::hours(12),
            ownership_verified: true,
            xuid: Some("2535412345678901".into()),
        }
    }

    #[test]
    fn encrypted_vault_roundtrip_stores_zero_plaintext_tokens() {
        let tmp = tempfile::tempdir().expect("tempdir");
        let store = AccountStore::encrypted_file_only(tmp.path().join("secrets"));
        let acc = sample_account();

        let outcome = store.save_account(&acc).expect("save account");
        assert_eq!(outcome.backend, CredentialBackend::EncryptedFile);

        // Verify neither accounts.json nor credentials.enc nor vault.key contains plaintext tokens
        for file_name in ["accounts.json", "credentials.enc", "vault.key"] {
            let path = store.secrets_dir().join(file_name);
            assert!(path.is_file(), "expected {file_name} to exist");
            let bytes = fs::read(&path).expect("read secret file");
            let text = String::from_utf8_lossy(&bytes);
            assert!(
                !text.contains("supersecret.access.jwt"),
                "{file_name} leaked access_token in plaintext!"
            );
            assert!(
                !text.contains("supersecret.refresh.token"),
                "{file_name} leaked refresh_token in plaintext!"
            );
        }

        let loaded = store.active_account(Some("Steve")).expect("load account");
        assert_eq!(loaded.username, acc.username);
        assert_eq!(loaded.uuid, acc.uuid);
        assert_eq!(loaded.access_token, acc.access_token);
        assert_eq!(loaded.refresh_token, acc.refresh_token);

        let removed = store.remove_account("Steve").expect("remove");
        assert!(removed.is_some());
        assert!(store.active_account(None).is_err());
    }
}

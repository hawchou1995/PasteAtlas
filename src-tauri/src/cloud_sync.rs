use std::{io::{Read, Write}, path::Path, time::Duration};

use anyhow::anyhow;
use argon2::{Algorithm, Argon2, Params, Version};
use chacha20poly1305::{aead::{Aead, KeyInit, Payload}, XChaCha20Poly1305, XNonce};
use rand::{rngs::OsRng, RngCore};
use serde::{Deserialize, Serialize};
use zeroize::{Zeroize, Zeroizing};

use crate::core::{AppError, Result};

pub(crate) const MAX_ENVELOPE_BYTES: usize = 64 * 1024;
pub(crate) const MAX_ITEMS: usize = 8;
const MAX_TEXT_BYTES: usize = 512;

pub(crate) fn object_name_valid(name: &str) -> bool {
    name.strip_prefix("paste3000-").and_then(|s| s.strip_suffix(".paste3000sync"))
        .is_some_and(|id| uuid::Uuid::parse_str(id).is_ok_and(|u| u.hyphenated().to_string() == id))
}
const MAGIC: &[u8] = b"PASTE3000SYNC1";
const SALT_LEN: usize = 16;
const NONCE_LEN: usize = 24;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    items: Vec<String>,
}

pub(crate) fn invalid() -> AppError {
    anyhow!("Invalid, unsupported, or unauthenticated encrypted sync snapshot").into()
}

pub(crate) fn validate_items(items: &[String]) -> Result<()> {
    if items.is_empty() || items.len() > MAX_ITEMS
        || items.iter().any(|text| text.is_empty() || text.len() > MAX_TEXT_BYTES
            || !crate::commands::sync_safe_text(text) || crate::clipboard::detect_text_sub_kind(text).is_some()) {
        return Err(invalid());
    }
    Ok(())
}

fn key(passphrase: &str, salt: &[u8]) -> Result<Zeroizing<[u8; 32]>> {
    if !(12..=128).contains(&passphrase.len()) || passphrase.chars().any(char::is_control) {
        return Err(anyhow!("Sync passphrase must be 12–128 UTF-8 bytes, with no control characters").into());
    }
    let parameters = Params::new(64 * 1024, 3, 1, Some(32)).map_err(|_| invalid())?;
    let kdf = Argon2::new(Algorithm::Argon2id, Version::V0x13, parameters);
    let mut key = Zeroizing::new([0; 32]);
    kdf.hash_password_into(passphrase.as_bytes(), salt, &mut *key).map_err(|_| invalid())?;
    Ok(key)
}

pub(crate) fn seal(items: Vec<String>, passphrase: &str) -> Result<Vec<u8>> {
    let mut snapshot = Snapshot { items };
    validate_items(&snapshot.items)?;
    let serialized = serde_json::to_vec(&snapshot).map_err(|_| invalid())?;
    for item in &mut snapshot.items { item.zeroize(); }
    let plaintext = Zeroizing::new(serialized);
    let mut salt = [0; SALT_LEN];
    let mut nonce = [0; NONCE_LEN];
    OsRng.try_fill_bytes(&mut salt).map_err(|_| invalid())?;
    OsRng.try_fill_bytes(&mut nonce).map_err(|_| invalid())?;
    let key = key(passphrase, &salt)?;
    let cipher = XChaCha20Poly1305::new_from_slice(&*key).map_err(|_| invalid())?;
    let mut header = Vec::with_capacity(MAGIC.len() + SALT_LEN + NONCE_LEN);
    header.extend_from_slice(MAGIC);
    header.extend_from_slice(&salt);
    header.extend_from_slice(&nonce);
    let encrypted = cipher.encrypt(XNonce::from_slice(&nonce), Payload { msg: &plaintext, aad: &header })
        .map_err(|_| invalid())?;
    header.extend_from_slice(&encrypted);
    if header.len() > MAX_ENVELOPE_BYTES { return Err(invalid()); }
    Ok(header)
}

pub(crate) fn envelope_valid(bytes: &[u8]) -> bool {
    bytes.starts_with(MAGIC) && bytes.len() >= MAGIC.len() + SALT_LEN + NONCE_LEN + 16
        && bytes.len() <= MAX_ENVELOPE_BYTES
}

pub(crate) fn open(bytes: &[u8], passphrase: &str) -> Result<Vec<String>> {
    if !envelope_valid(bytes) { return Err(invalid()); }
    let nonce_start = MAGIC.len() + SALT_LEN;
    let header_end = nonce_start + NONCE_LEN;
    let key = key(passphrase, &bytes[MAGIC.len()..nonce_start])?;
    let cipher = XChaCha20Poly1305::new_from_slice(&*key).map_err(|_| invalid())?;
    let plaintext = Zeroizing::new(cipher.decrypt(XNonce::from_slice(&bytes[nonce_start..header_end]),
        Payload { msg: &bytes[header_end..], aad: &bytes[..header_end] }).map_err(|_| invalid())?);
    let snapshot: Snapshot = serde_json::from_slice(&plaintext).map_err(|_| invalid())?;
    validate_items(&snapshot.items)?;
    Ok(snapshot.items)
}

fn sync_path(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()).is_some_and(|s| s.eq_ignore_ascii_case("paste3000sync"))
}
pub(crate) fn save_file(path: &Path, bytes: &[u8]) -> Result<()> {
    if !sync_path(path) || !envelope_valid(bytes) { return Err(invalid()); }
    let parent = path.parent().ok_or_else(invalid)?;
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(|_| invalid())?;
    file.write_all(bytes).map_err(|_| invalid())?;
    file.persist_noclobber(path).map_err(|_| AppError::Clipboard("Choose a new sync filename; existing files are not overwritten".into()))?;
    Ok(())
}
pub(crate) fn load_file(path: &Path) -> Result<Vec<u8>> {
    if !sync_path(path) || !std::fs::symlink_metadata(path).map_err(|_|invalid())?.is_file() {
        return Err(invalid());
    }
    let file = std::fs::File::open(path).map_err(|_|invalid())?;
    if !file.metadata().map_err(|_|invalid())?.is_file() { return Err(invalid()); }
    let mut bytes = Vec::new();
    file.take((MAX_ENVELOPE_BYTES + 1) as u64).read_to_end(&mut bytes).map_err(|_|invalid())?;
    if !envelope_valid(&bytes) { return Err(invalid()); }
    Ok(bytes)
}

/// User enters an object URL and dedicated app credential once; never serialized to settings.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct WebDavRequest {
    url: String,
    username: String,
    password: String,
}

impl Drop for WebDavRequest {
    fn drop(&mut self) {
        self.username.zeroize();
        self.password.zeroize();
    }
}
impl WebDavRequest {
    fn endpoint(&self) -> Result<url::Url> {
        if self.url.len() > 2048 || self.username.len() > 256 || self.password.len() > 1024
            || self.username.trim().is_empty() || self.username.contains(':') || self.password.is_empty()
            || self.username.chars().any(char::is_control) || self.password.chars().any(char::is_control) {
            return Err(invalid());
        }
        let url = url::Url::parse(&self.url).map_err(|_| invalid())?;
        if url.scheme() != "https" || url.host_str().is_none() || !url.username().is_empty()
            || url.password().is_some() || url.query().is_some() || url.fragment().is_some()
            || !url.path_segments().and_then(|mut segments| segments.next_back()).is_some_and(object_name_valid) {
            return Err(anyhow!("WebDAV requires an HTTPS object URL named paste3000-<UUID>.paste3000sync, without embedded credentials or query").into());
        }
        Ok(url)
    }

    pub(crate) fn reviewed_target(&self) -> Result<String> {
        let url = self.endpoint()?;
        Ok(url.to_string())
    }
}

pub(crate) fn client() -> Result<reqwest::Client> {
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(30))
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .referer(false)
        .https_only(true)
        .no_proxy()
        .build()
        .map_err(|_| anyhow!("Could not initialize secure sync transport").into())
}

fn webdav_put_request(request: &WebDavRequest, bytes: &[u8]) -> Result<reqwest::RequestBuilder> {
    if !envelope_valid(bytes) { return Err(invalid()); }
    Ok(client()?.put(request.endpoint()?)
        .basic_auth(&request.username, Some(&request.password))
        .header(reqwest::header::IF_NONE_MATCH, "*")
        .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
        .body(bytes.to_vec()))
}

pub(crate) async fn put_webdav(request: WebDavRequest, bytes: &[u8]) -> Result<()> {
    let response = webdav_put_request(&request, bytes)?.send().await
        .map_err(|_| AppError::Clipboard("WebDAV upload failed".into()))?;
    if response.status() == reqwest::StatusCode::PRECONDITION_FAILED
        || response.status() == reqwest::StatusCode::CONFLICT {
        return Err(anyhow!("Sync conflict: choose a new object URL; nothing is overwritten").into());
    }
    if response.status() != reqwest::StatusCode::CREATED {
        return Err(anyhow!("WebDAV did not confirm creation of a new object").into());
    }
    Ok(())
}

pub(crate) async fn get_webdav(request: WebDavRequest) -> Result<Vec<u8>> {
    let endpoint = request.endpoint()?;
    let mut response = client()?.get(endpoint)
        .basic_auth(&request.username, Some(&request.password))
        .send().await.map_err(|_| AppError::Clipboard("WebDAV download failed".into()))?;
    if response.status() != reqwest::StatusCode::OK
        || response.content_length().is_some_and(|len| len > MAX_ENVELOPE_BYTES as u64) {
        return Err(invalid());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_|invalid())? {
        if bytes.len() + chunk.len() > MAX_ENVELOPE_BYTES { return Err(invalid()); }
        bytes.extend_from_slice(&chunk);
    }
    if !envelope_valid(&bytes) { return Err(invalid()); }
    Ok(bytes)
}

pub(crate) const IMPORT_SOURCE_ID: &str = "paste3000.encrypted-import";
const IMPORT_SOURCE_NAME: &str = "Paste3000 encrypted import";

pub(crate) async fn group_name(pool: &sqlx::SqlitePool, id: Option<&str>) -> Result<Option<String>> {
    let Some(id) = id else { return Ok(None); };
    if uuid::Uuid::parse_str(id).is_err() { return Err(invalid()); }
    sqlx::query_scalar::<_, String>("SELECT name FROM clipboard_groups WHERE id = ? AND is_hidden = 0")
        .bind(id).fetch_optional(pool).await.map_err(|_| invalid())?
        .map(Some).ok_or_else(invalid)
}

/// Append a locally reviewed snapshot without changing any original rows, order, pins or notes.
pub(crate) async fn append_snapshot(
    pool: &sqlx::SqlitePool, texts: &[String], group_id: Option<&str>, expected_group: Option<&str>,
) -> Result<usize> {
    validate_items(texts)?;
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.map_err(|_| invalid())?;
    if let Some(id) = group_id {
        let name = sqlx::query_scalar::<_, String>("SELECT name FROM clipboard_groups WHERE id = ? AND is_hidden = 0")
            .bind(id).fetch_optional(&mut *tx).await.map_err(|_| invalid())?;
        if name.as_deref() != expected_group || expected_group.is_none() { return Err(invalid()); }
    } else if expected_group.is_some() { return Err(invalid()); }
    let platform = if cfg!(target_os = "macos") { "macos" } else { "windows" };
    let now = chrono::Utc::now();
    let mut count = 0;
    for text in texts {
        let hash = crate::db::items::content_hash(crate::db::models::ClipboardKind::Text, text);
        // Check before creating synthetic source metadata. Duplicate rows remain untouched.
        let existing: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM clipboard_items WHERE content_hash = ?)")
            .bind(&hash).fetch_one(&mut *tx).await.map_err(|_| invalid())?;
        if existing { continue; }
        sqlx::query("INSERT INTO clipboard_apps(id,name,platform,created_at,updated_at)
            VALUES(?,?,?,?,?) ON CONFLICT(id) DO NOTHING")
            .bind(IMPORT_SOURCE_ID).bind(IMPORT_SOURCE_NAME).bind(platform).bind(now).bind(now)
            .execute(&mut *tx).await.map_err(|_| invalid())?;
        let result = sqlx::query("INSERT INTO clipboard_items(id,kind,group_id,source_app_id,content,content_hash,search_text,summary,size,platform,created_at,updated_at)
            SELECT ?, 'text', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?
            WHERE NOT EXISTS (SELECT 1 FROM clipboard_items WHERE content_hash = ?)")
            .bind(uuid::Uuid::new_v4().to_string()).bind(group_id).bind(IMPORT_SOURCE_ID)
            .bind(text).bind(&hash).bind(text).bind(text).bind(text.len() as i64).bind(platform)
            .bind(now).bind(now).bind(&hash)
            .execute(&mut *tx).await.map_err(|_| invalid())?;
        count += result.rows_affected() as usize;
    }
    tx.commit().await.map_err(|_| invalid())?;
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    const PASSWORD: &str = "synthetic passphrase for tests";
    #[test]
    fn encrypted_roundtrip_rejects_tampering_and_wrong_password() {
        let items = vec!["Synthetic note only".to_owned(), "Sample checklist".to_owned()];
        let bytes = seal(items.clone(), PASSWORD).unwrap();
        assert!(!bytes.windows(items[0].len()).any(|window| window == items[0].as_bytes()));
        assert_eq!(open(&bytes, PASSWORD).unwrap(), items);
        assert!(open(&bytes, "wrong synthetic password").is_err());
        let mut bad = bytes.clone();
        let last = bad.len() - 1;
        bad[last] ^= 1;
        assert!(open(&bad, PASSWORD).is_err());
        let second = seal(items, PASSWORD).unwrap();
        assert_ne!(second, bytes);
    }

    #[test]
    fn rejects_secrets_oversize_and_plain_import() {
        assert!(seal(vec!["password: synthetic".into()], PASSWORD).is_err());
        assert!(seal(vec!["x".repeat(513)], PASSWORD).is_err());
        assert!(seal(vec!["note".into(); 9], PASSWORD).is_err());
        assert!(seal(vec!["note".into()], "short").is_err());
        assert!(open(b"not encrypted", PASSWORD).is_err());
        assert!(open(&vec![0; MAX_ENVELOPE_BYTES + 1], PASSWORD).is_err());
    }

    #[test]
    fn file_transport_refuses_overwrite_and_non_snapshot_files() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test.paste3000sync");
        let bytes = seal(vec!["Synthetic note".into()], PASSWORD).unwrap();
        save_file(&file, &bytes).unwrap();
        assert!(save_file(&file, &bytes).is_err());
        assert_eq!(load_file(&file).unwrap(), bytes);
        assert!(save_file(&dir.path().join("other.txt"), &bytes).is_err());
    }

    #[tokio::test]
    async fn append_only_is_atomic_deduplicated_and_preserves_original() {
        let pool = crate::db::test_support::memory_pool().await;
        let original = "Synthetic note";
        let hash = crate::db::items::content_hash(crate::db::models::ClipboardKind::Text, original);
        sqlx::query("INSERT INTO clipboard_items(id,kind,content,content_hash,platform,created_at,updated_at,is_favorite, use_count)
           VALUES('original','text',?,?,'windows','2026-01-01T00:00:00Z','2026-01-01T00:00:00Z',1,5)")
            .bind(original).bind(hash).execute(&pool).await.unwrap();
        let items = vec![original.to_owned(), "New synthetic note".into(), "New synthetic note".into()];
        assert_eq!(append_snapshot(&pool, &items, None, None).await.unwrap(), 1);
        assert_eq!(append_snapshot(&pool, &items, None, None).await.unwrap(), 0);
        let original_row: (i64, i64) = sqlx::query_as("SELECT is_favorite,use_count FROM clipboard_items WHERE id='original'")
            .fetch_one(&pool).await.unwrap();
        assert_eq!(original_row, (1, 5));
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clipboard_items").fetch_one(&pool).await.unwrap();
        assert_eq!(count, 2);
        let invalid_items = vec!["Another synthetic note".into(), "password: synthetic".into()];
        assert!(append_snapshot(&pool, &invalid_items, None, None).await.is_err());
        let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM clipboard_items").fetch_one(&pool).await.unwrap();
        assert_eq!(count, 2);
    }

    #[test]
    fn webdav_accepts_only_explicit_https_object_url() {
        fn request(url: &str) -> WebDavRequest {
            WebDavRequest { url: url.into(), username: "test".into(), password: "test-password".into() }
        }
        assert!(request("https://example.test/sync/paste3000-00000000-0000-4000-8000-000000000001.paste3000sync").reviewed_target().is_ok());
        let fixture = seal(vec!["Synthetic note".into()], PASSWORD).unwrap();
        let valid_request = request("https://example.test/sync/paste3000-00000000-0000-4000-8000-000000000001.paste3000sync");
        let built = webdav_put_request(&valid_request, &fixture).unwrap().build().unwrap();
        assert_eq!(built.method(), reqwest::Method::PUT);
        assert_eq!(built.headers()[reqwest::header::IF_NONE_MATCH], "*");
        assert_eq!(built.body().and_then(|b| b.as_bytes()), Some(fixture.as_slice()));
        assert!(webdav_put_request(&valid_request, b"plaintext").is_err());
        for url in ["http://example.test/test.paste3000sync", "https://user:pass@example.test/a.paste3000sync",
            "https://example.test/a.paste3000sync?token=example", "https://example.test/folder/",
            "https://example.test/a.paste3000sync#fragment"] {
            assert!(request(url).reviewed_target().is_err());
        }
    }
}

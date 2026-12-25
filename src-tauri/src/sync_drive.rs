//! Manual Google Drive appDataFolder transport. No account sign-in or token storage.
//! Called only after local encrypted snapshot review; never receives clipboard plaintext.
use crate::{
    cloud_sync::{client, envelope_valid, object_name_valid, MAX_ENVELOPE_BYTES},
    core::{AppError, Result},
};
use reqwest::header::{HeaderValue, AUTHORIZATION, CONTENT_TYPE};
use serde::Deserialize;
use serde_json::json;
use url::Url;
use zeroize::{Zeroize, Zeroizing};

const DRIVE_FILES: &str = "https://www.googleapis.com/drive/v3/files";
const DRIVE_UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3/files";
const MARKER: &str = "encrypted-v1";
const FIELDS: &str = "id,name,mimeType,size,spaces,appProperties,capabilities(canDownload)";
const MAX_METADATA: usize = 16 * 1024;

fn failure(message: &'static str) -> AppError {
    AppError::Other(anyhow::anyhow!(message))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DriveRequest {
    snapshot_id: String,
    access_token: String,
}

impl DriveRequest {
    fn object_name(&self) -> Result<String> {
        let name = format!("paste3000-{}.paste3000sync", self.snapshot_id);
        if !object_name_valid(&name) {
            return Err(failure("Invalid Drive snapshot identity"));
        }
        Ok(name)
    }

    fn auth(&self) -> Result<HeaderValue> {
        if self.access_token.is_empty()
            || self.access_token.len() > 2048
            || !self.access_token.bytes().all(|b| {
                b.is_ascii_alphanumeric() || b"-._~+/=".contains(&b)
            })
        {
            return Err(failure("Invalid Drive access token"));
        }
        let value = Zeroizing::new(format!("Bearer {}", self.access_token));
        let mut header = HeaderValue::from_str(value.as_str())
            .map_err(|_| failure("Invalid Drive access token"))?;
        header.set_sensitive(true);
        Ok(header)
    }

    pub(crate) fn reviewed_target(&self, upload: bool) -> Result<String> {
        self.auth()?;
        Ok(format!(
            "Google Drive / appDataFolder / {} ({})",
            self.object_name()?,
            if upload { "new encrypted snapshot" } else { "read encrypted snapshot" }
        ))
    }
}

impl Drop for DriveRequest {
    fn drop(&mut self) {
        self.access_token.zeroize();
    }
}

fn list_url(name: &str) -> Result<Url> {
    if !object_name_valid(name) {
        return Err(failure("Invalid Drive snapshot identity"));
    }
    let mut endpoint = Url::parse(DRIVE_FILES).map_err(|_| failure("Invalid Drive endpoint"))?;
    let query = format!(
        "'appDataFolder' in parents and trashed = false and name = '{name}' and appProperties has {{ key='paste3000Format' and value='{MARKER}' }}"
    );
    endpoint
        .query_pairs_mut()
        .append_pair("spaces", "appDataFolder")
        .append_pair("q", &query)
        .append_pair("pageSize", "2")
        .append_pair("fields", &format!("nextPageToken,incompleteSearch,files({FIELDS})"));
    Ok(endpoint)
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveFile {
    id: String,
    name: String,
    mime_type: String,
    size: String,
    spaces: Vec<String>,
    app_properties: std::collections::HashMap<String, String>,
    capabilities: DriveCapabilities,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveCapabilities {
    can_download: bool,
}

impl DriveFile {
    fn validated_size(&self, name: &str) -> Result<usize> {
        let size = self.size.parse::<usize>().unwrap_or_default();
        if self.name != name
            || self.id.is_empty()
            || self.id.len() > 256
            || !self.id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
            || self.mime_type != "application/octet-stream"
            || self.spaces.len() != 1
            || self.spaces[0] != "appDataFolder"
            || self.app_properties.get("paste3000Format").map(String::as_str) != Some(MARKER)
            || !self.capabilities.can_download
            || size == 0
            || size > MAX_ENVELOPE_BYTES
        {
            return Err(failure("Drive snapshot metadata is not supported"));
        }
        Ok(size)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct DriveList {
    files: Vec<DriveFile>,
    next_page_token: Option<String>,
    #[serde(default)]
    incomplete_search: bool,
}

fn exact_file(body: &[u8], name: &str) -> Result<Option<DriveFile>> {
    let mut list: DriveList = serde_json::from_slice(body)
        .map_err(|_| failure("Invalid Drive snapshot listing"))?;
    // Duplicate names are possible in Drive; never choose a result arbitrarily.
    if list.incomplete_search || list.next_page_token.is_some() || list.files.len() > 1 {
        return Err(failure("Drive snapshot conflict; choose a new snapshot identity"));
    }
    let file = list.files.pop();
    if let Some(ref file) = file {
        file.validated_size(name)?;
    }
    Ok(file)
}

fn multipart(name: &str, encrypted: &[u8]) -> Result<(String, Vec<u8>)> {
    let boundary = format!("paste3000-{}", uuid::Uuid::new_v4());
    let metadata = serde_json::to_vec(&json!({
        "name": name,
        "parents": ["appDataFolder"],
        "mimeType": "application/octet-stream",
        "appProperties": {"paste3000Format": MARKER}
    }))
    .map_err(|_| failure("Could not prepare Drive snapshot"))?;
    if encrypted
        .windows(boundary.len())
        .any(|window| window == boundary.as_bytes())
    {
        return Err(failure("Could not prepare Drive snapshot; retry manually"));
    }
    let mut body = Vec::with_capacity(encrypted.len() + metadata.len() + 256);
    body.extend_from_slice(
        format!("--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(&metadata);
    body.extend_from_slice(
        format!("\r\n--{boundary}\r\nContent-Type: application/octet-stream\r\n\r\n")
            .as_bytes(),
    );
    body.extend_from_slice(encrypted);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());
    Ok((boundary, body))
}

/// Read bounded response and redact errors (provider bodies can contain private data).
async fn response_bytes(call: reqwest::RequestBuilder, max: usize) -> Result<Vec<u8>> {
    let mut response = call
        .send()
        .await
        .map_err(|_| failure("Drive request failed or timed out; no automatic retry"))?;
    if !response.status().is_success() {
        return Err(failure("Drive rejected request; check authorization and snapshot identity"));
    }
    if response.content_length().is_some_and(|len| len > max as u64) {
        return Err(failure("Drive response exceeded size limit"));
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| failure("Drive request failed"))? {
        if chunk.len() > max - body.len() {
            return Err(failure("Drive response exceeded size limit"));
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

async fn lookup(client: &reqwest::Client, auth: &HeaderValue, name: &str) -> Result<Option<DriveFile>> {
    let body = response_bytes(
        client.get(list_url(name)?).header(AUTHORIZATION, auth.clone()),
        MAX_METADATA,
    )
    .await?;
    exact_file(&body, name)
}

fn unverified_create() -> AppError {
    failure("Drive upload result uncertain or conflicted; no automatic retry")
}

/// The list/create sequence cannot make names atomic in Drive. Recheck after creation
/// and require that the one exact result is this request's returned object.
fn verify_created_lookup(
    observed: Result<Option<DriveFile>>,
    created: &DriveFile,
    name: &str,
    size: usize,
) -> Result<()> {
    match observed {
        Ok(Some(file))
            if file.id == created.id
                && file.validated_size(name).ok() == Some(size)
                && created.validated_size(name).ok() == Some(size) => Ok(()),
        _ => Err(unverified_create()),
    }
}

fn upload_url() -> Result<Url> {
    let mut endpoint = Url::parse(DRIVE_UPLOAD).map_err(|_| failure("Invalid Drive endpoint"))?;
    endpoint.query_pairs_mut().append_pair("uploadType", "multipart").append_pair("fields", FIELDS);
    Ok(endpoint)
}

fn download_url(file_id: &str) -> Result<Url> {
    if file_id.is_empty() || file_id.len() > 256 ||
        !file_id.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)) {
        return Err(failure("Invalid Drive file identity"));
    }
    let mut endpoint = Url::parse(&format!("{DRIVE_FILES}/{file_id}"))
        .map_err(|_| failure("Invalid Drive endpoint"))?;
    endpoint.query_pairs_mut().append_pair("alt", "media");
    Ok(endpoint)
}

pub(crate) async fn put_snapshot(request: DriveRequest, ciphertext: &[u8]) -> Result<()> {
    if !envelope_valid(ciphertext) {
        return Err(failure("Invalid encrypted snapshot"));
    }
    let name = request.object_name()?;
    let auth = request.auth()?;
    let client = client()?;
    // Append-only create. Drive can permit duplicate names: never retry automatically.
    if lookup(&client, &auth, &name).await?.is_some() {
        return Err(failure("Drive snapshot already exists; choose a new snapshot identity"));
    }
    let (boundary, body) = multipart(&name, ciphertext)?;
    let response = response_bytes(
        client
            .post(upload_url()?)
            .header(AUTHORIZATION, auth.clone())
            .header(CONTENT_TYPE, format!("multipart/related; boundary={boundary}"))
            .body(body),
        MAX_METADATA,
    )
    .await
    .map_err(|_| unverified_create())?;
    let file: DriveFile = serde_json::from_slice(&response)
        .map_err(|_| unverified_create())?;
    if file.validated_size(&name).ok() != Some(ciphertext.len()) {
        return Err(unverified_create());
    }
    // Detect a competing create or unobservable write; never delete either object.
    verify_created_lookup(lookup(&client, &auth, &name).await, &file, &name, ciphertext.len())
}

pub(crate) async fn get_snapshot(request: DriveRequest) -> Result<Vec<u8>> {
    let name = request.object_name()?;
    let auth = request.auth()?;
    let client = client()?;
    let file = lookup(&client, &auth, &name)
        .await?
        .ok_or_else(|| failure("Drive snapshot not found in appDataFolder"))?;
    let size = file.validated_size(&name)?;
    // Only ID from the exact appDataFolder query, validated above.
    let endpoint = download_url(&file.id)?;
    let body = response_bytes(
        client
            .get(endpoint)
            .header(AUTHORIZATION, auth),
        MAX_ENVELOPE_BYTES,
    )
    .await?;
    if body.len() != size || !envelope_valid(&body) {
        return Err(failure("Invalid encrypted Drive snapshot"));
    }
    Ok(body)
}


#[cfg(test)]
mod tests {
    use super::*;

    const SID: &str = "a0024ef4-eb13-4ed8-aa12-0f005a1b2c3d";
    const NAME: &str = "paste3000-a0024ef4-eb13-4ed8-aa12-0f005a1b2c3d.paste3000sync";

    fn request(id: &str, token: &str) -> DriveRequest {
        DriveRequest { snapshot_id: id.into(), access_token: token.into() }
    }

    #[test]
    fn review_target_contains_only_immutable_snapshot_identity() {
        let r = request(SID, "synthetic-token");
        assert_eq!(r.object_name().unwrap(), NAME);
        let target = r.reviewed_target(true).unwrap();
        assert!(target.contains(NAME));
        assert!(target.contains("appDataFolder"));
        assert!(!target.contains("synthetic-token"));
        assert!(request("../escape?x=1", "synthetic-token").reviewed_target(false).is_err());
        assert!(request(SID, "token\r\ninvalid").reviewed_target(true).is_err());
    }

    #[test]
    fn transfer_urls_use_only_fixed_official_parameters() {
        let upload = upload_url().unwrap();
        assert_eq!(upload.host_str(), Some("www.googleapis.com"));
        let fields: std::collections::HashMap<_, _> = upload.query_pairs().into_owned().collect();
        assert_eq!(fields.len(), 2);
        assert_eq!(fields.get("uploadType").map(String::as_str), Some("multipart"));
        assert_eq!(fields.get("fields").map(String::as_str), Some(FIELDS));
        let download = download_url("synthetic-id").unwrap();
        assert_eq!(download.path(), "/drive/v3/files/synthetic-id");
        assert_eq!(download.query(), Some("alt=media"));
        assert!(download_url("../escape").is_err());
    }

    #[test]
    fn bearer_secret_is_redacted_and_never_a_query_parameter() {
        let r = request(SID, "synthetic-token");
        let auth = r.auth().unwrap();
        assert!(auth.is_sensitive());
        assert!(!format!("{auth:?}").contains("synthetic-token"));
        assert!(!list_url(NAME).unwrap().as_str().contains("synthetic-token"));
    }

    #[test]
    fn request_schema_disallows_urls_and_provider_file_ids() {
        for body in [
            serde_json::json!({"snapshotId": SID, "accessToken": "token", "url":"https://example.invalid"}),
            serde_json::json!({"snapshotId": SID, "accessToken": "token", "fileId":"other-id"}),
        ] {
            assert!(serde_json::from_value::<DriveRequest>(body).is_err());
        }
    }

    #[test]
    fn list_is_app_data_exact_name_marker_and_bounded() {
        let url = list_url(NAME).unwrap();
        assert_eq!(url.as_str().split('?').next().unwrap(), DRIVE_FILES);
        let params: std::collections::HashMap<_, _> = url.query_pairs().into_owned().collect();
        assert_eq!(params["spaces"], "appDataFolder");
        assert!(params["q"].contains("'appDataFolder' in parents"));
        assert!(params["q"].contains(NAME));
        assert!(params["q"].contains(MARKER));
        assert_eq!(params["pageSize"], "2");
    }

    fn file_fixture(name: &str) -> serde_json::Value {
        serde_json::json!({
            "id":"synthetic-id",
            "name":name,
            "mimeType":"application/octet-stream",
            "size":"43",
            "spaces":["appDataFolder"],
            "appProperties":{"paste3000Format":"encrypted-v1"},
            "capabilities":{"canDownload":true}
        })
    }

    #[test]
    fn listing_rejects_duplicate_pagination_and_wrong_space() {
        let valid = file_fixture(NAME);
        let empty = serde_json::json!({"files":[]});
        assert!(exact_file(&serde_json::to_vec(&empty).unwrap(), NAME).unwrap().is_none());
        let one = serde_json::json!({"files":[valid.clone()]});
        assert_eq!(exact_file(&serde_json::to_vec(&one).unwrap(), NAME).unwrap().unwrap().id, "synthetic-id");
        let duplicate = serde_json::json!({"files":[valid.clone(),valid.clone()]});
        assert!(exact_file(&serde_json::to_vec(&duplicate).unwrap(), NAME).is_err());
        let more = serde_json::json!({"files":[valid.clone()], "nextPageToken":"unknown-page"});
        assert!(exact_file(&serde_json::to_vec(&more).unwrap(), NAME).is_err());
        let mut wrong = valid.clone();
        wrong["spaces"] = serde_json::json!(["drive"]);
        let wrong = serde_json::json!({"files":[wrong]});
        assert!(exact_file(&serde_json::to_vec(&wrong).unwrap(), NAME).is_err());
        let mut missing_marker = valid.clone();
        missing_marker["appProperties"] = serde_json::json!({});
        let wrong = serde_json::json!({"files":[missing_marker]});
        assert!(exact_file(&serde_json::to_vec(&wrong).unwrap(), NAME).is_err());
        let mut large = valid.clone();
        large["size"] = serde_json::json!("999999");
        let wrong = serde_json::json!({"files":[large]});
        assert!(exact_file(&serde_json::to_vec(&wrong).unwrap(), NAME).is_err());
        let mut unsafe_id = valid;
        unsafe_id["id"] = serde_json::json!("../other");
        let wrong = serde_json::json!({"files":[unsafe_id]});
        assert!(exact_file(&serde_json::to_vec(&wrong).unwrap(), NAME).is_err());
    }

    #[test]
    fn post_create_lookup_must_match_created_id_and_size() {
        let created: DriveFile = serde_json::from_value(file_fixture(NAME)).unwrap();
        let found = || serde_json::from_value(file_fixture(NAME)).unwrap();
        assert!(verify_created_lookup(Ok(Some(found())), &created, NAME, 43).is_ok());
        assert!(verify_created_lookup(Ok(None), &created, NAME, 43).is_err());
        assert!(verify_created_lookup(Ok(Some(found())), &created, NAME, 1).is_err());
        let mut wrong = file_fixture(NAME);
        wrong["id"] = serde_json::json!("other-id");
        let wrong_id = serde_json::from_value(wrong).unwrap();
        assert!(verify_created_lookup(Ok(Some(wrong_id)), &created, NAME, 43).is_err());
        let conflict = Err(failure("provider-private-error"));
        let message = verify_created_lookup(conflict, &created, NAME, 43)
            .unwrap_err().to_string();
        assert!(message.contains("no automatic retry"));
        assert!(!message.contains("provider-private-error"));
    }

    #[test]
    fn incomplete_listing_is_not_an_absence_proof() {
        let partial = serde_json::json!({"files":[], "incompleteSearch":true});
        assert!(exact_file(&serde_json::to_vec(&partial).unwrap(), NAME).is_err());
    }

    #[test]
    fn multipart_metadata_is_hidden_app_data_only() {
        let (boundary, body) = multipart(NAME, b"opaque synthetic body").unwrap();
        let body = String::from_utf8(body).unwrap();
        assert!(body.starts_with(&format!("--{boundary}\r\nContent-Type: application/json; charset=UTF-8\r\n\r\n")));
        assert!(body.contains("\"parents\":[\"appDataFolder\"]"));
        assert!(body.contains("\"paste3000Format\":\"encrypted-v1\""));
        assert!(body.contains(NAME));
        assert!(body.contains("\r\nContent-Type: application/octet-stream\r\n\r\nopaque synthetic body\r\n"));
        assert!(body.ends_with(&format!("--{boundary}--\r\n")));
    }
}

//! Manual, object-scoped S3 transfer of encrypted Paste3000 snapshots.
//! The URL is a bearer capability. It must never be persisted, logged, or
//! returned to the frontend after use. Native callers must obtain approval
//! against reviewed_target before either network operation.
use crate::{cloud_sync::{client, envelope_valid, object_name_valid, MAX_ENVELOPE_BYTES}, core::{AppError, Result}};
use chrono::{NaiveDateTime, Utc};
use reqwest::{header, StatusCode};
use serde::Deserialize;
use std::collections::BTreeMap;
use url::Url;
use zeroize::Zeroize;

const MAX_BYTES: usize = MAX_ENVELOPE_BYTES;
const MAX_URL: usize = 8192;
const MAX_EXPIRY_SECONDS: i64 = 900;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct S3Request {
    pub(crate) url: String,
}

impl Drop for S3Request {
    fn drop(&mut self) {
        self.url.zeroize();
    }
}

impl S3Request {
    /// The native approval dialog sees only the validated object address, not
    /// any query credential. The same request is revalidated after approval.
    pub(crate) fn reviewed_target(&self, upload: bool) -> Result<String> {
        preview(self, if upload { Operation::Put } else { Operation::Get })
    }
}

#[derive(Clone, Copy)]
enum Operation {
    Put,
    Get,
}

fn error(message: &'static str) -> AppError {
    AppError::Other(anyhow::anyhow!(message))
}

fn invalid() -> AppError {
    error("Invalid, expired or unsupported S3 snapshot URL.")
}

fn network() -> AppError {
    error("S3 snapshot transfer failed; request was not retried.")
}

fn safe_label(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 63
        && value.as_bytes()[0].is_ascii_alphanumeric()
        && value.as_bytes()[value.len() - 1].is_ascii_alphanumeric()
        && value.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

// Deliberately only standard AWS S3 object endpoints, not websites, arbitrary
// hosts, access points, IPs or generic cloud URLs. Other S3-compatible servers
// will require an explicitly configured and validated endpoint in a later adapter.
fn aws_host(host: &str, signed_region: &str) -> bool {
    let Some(service) = host.strip_suffix(".amazonaws.com.cn")
        .filter(|_| signed_region.starts_with("cn-"))
        .or_else(|| host.strip_suffix(".amazonaws.com").filter(|_| !signed_region.starts_with("cn-")))
    else {
        return false;
    };
    let labels: Vec<&str> = service.split('.').collect();
    if !labels.iter().all(|label| safe_label(label)) {
        return false;
    }
    match labels.as_slice() {
        [.., "s3"] => signed_region == "us-east-1",
        [.., "s3", region] => *region == signed_region,
        _ => false,
    }
}

fn immutable_path(path: &str) -> bool {
    if !path.starts_with('/') || path.len() > 1024 {
        return false;
    }
    let segments: Vec<&str> = path[1..].split('/').collect();
    if segments.iter().any(|s| {
        s.is_empty() || *s == "." || *s == ".."
            || !s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    }) {
        return false;
    }
    segments.last().is_some_and(|name| object_name_valid(name))
}

fn validate(request: &S3Request, operation: Operation) -> Result<Url> {
    let raw = &request.url;
    if raw.len() > MAX_URL || raw.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(invalid());
    }
    let url = Url::parse(raw).map_err(|_| invalid())?;
    let host = url.host_str().ok_or_else(invalid)?;
    let raw_path = raw.strip_prefix("https://")
        .and_then(|without_scheme| without_scheme.split('?').next())
        .and_then(|authority_path| authority_path.split_once('/'))
        .map(|(authority, path)| (authority, format!("/{path}")))
        .ok_or_else(invalid)?;
    if url.scheme() != "https" || url.port().is_some() || !url.username().is_empty()
        || url.password().is_some() || url.fragment().is_some()
        || raw_path.0 != host || raw_path.1 != url.path() || !immutable_path(url.path())
    {
        return Err(invalid());
    }
    let mut fields = BTreeMap::new();
    for (key, value) in url.query_pairs() {
        if !matches!(key.as_ref(),
            "X-Amz-Algorithm" | "X-Amz-Credential" | "X-Amz-Date" | "X-Amz-Expires"
            | "X-Amz-SignedHeaders" | "X-Amz-Signature" | "X-Amz-Security-Token"
            | "X-Amz-Content-Sha256" | "x-id")
            || value.is_empty() || value.chars().any(char::is_control)
            || fields.insert(key.into_owned(), value.into_owned()).is_some()
        {
            return Err(invalid());
        }
    }
    let field = |key: &str| -> Result<&str> {
        fields.get(key).map(String::as_str).ok_or_else(invalid)
    };
    if field("X-Amz-Algorithm")? != "AWS4-HMAC-SHA256" {
        return Err(invalid());
    }
    let date = field("X-Amz-Date")?;
    let issued = NaiveDateTime::parse_from_str(date, "%Y%m%dT%H%M%SZ").map_err(|_| invalid())?;
    let expiry = field("X-Amz-Expires")?.parse::<i64>().map_err(|_| invalid())?;
    let age = Utc::now().signed_duration_since(issued.and_utc()).num_seconds();
    if !(1..=MAX_EXPIRY_SECONDS).contains(&expiry) || age < -60 || age >= expiry {
        return Err(invalid());
    }
    let scope: Vec<&str> = field("X-Amz-Credential")?.split('/').collect();
    if scope.len() != 5 || !(8..=128).contains(&scope[0].len())
        || !scope[0].bytes().all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        || scope[1] != issued.format("%Y%m%d").to_string()
        || scope[3] != "s3" || scope[4] != "aws4_request" || !aws_host(host, scope[2])
    {
        return Err(invalid());
    }
    let signature = field("X-Amz-Signature")?;
    if signature.len() != 64 || !signature.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(invalid());
    }
    let (headers, object_action) = match operation {
        Operation::Put => ("host;if-none-match", "PutObject"),
        Operation::Get => ("host", "GetObject"),
    };
    let signed_headers = field("X-Amz-SignedHeaders")?;
    if signed_headers != headers
        && !(matches!(operation, Operation::Put)
            && signed_headers == "content-type;host;if-none-match")
    {
        return Err(invalid());
    }
    if fields.get("x-id").is_some_and(|v| v != object_action)
        || fields.get("X-Amz-Content-Sha256").is_some_and(|v| v != "UNSIGNED-PAYLOAD")
    {
        return Err(invalid());
    }
    // Structural validation narrows the credential's scope; AWS itself must
    // cryptographically authenticate the signature and HTTP method.
    Ok(url)
}

fn preview(request: &S3Request, operation: Operation) -> Result<String> {
    let mut url = validate(request, operation)?;
    url.set_query(None);
    Ok(url.to_string())
}

fn bounded_size(size: usize) -> Result<()> {
    if size == 0 || size > MAX_BYTES {
        return Err(error("S3 encrypted snapshot size is outside the allowed range."));
    }
    Ok(())
}

fn validate_status(status: StatusCode, operation: Operation) -> Result<()> {
    if matches!(operation, Operation::Put)
        && matches!(status, StatusCode::CONFLICT | StatusCode::PRECONDITION_FAILED)
    {
        return Err(error("S3 snapshot already exists or a concurrent write occurred. Nothing was overwritten."));
    }
    if status != StatusCode::OK {
        return Err(network());
    }
    Ok(())
}

pub(crate) async fn put_snapshot(request: S3Request, ciphertext: &[u8]) -> Result<()> {
    bounded_size(ciphertext.len())?;
    if !envelope_valid(ciphertext) {
        return Err(error("Expected an encrypted Paste3000 snapshot."));
    }
    let url = validate(&request, Operation::Put)?;
    let response = client()?.put(url)
        .header(header::IF_NONE_MATCH, "*")
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .body(ciphertext.to_vec())
        .send().await.map_err(|_| network())?;
    validate_status(response.status(), Operation::Put)
}

pub(crate) async fn get_snapshot(request: S3Request) -> Result<Vec<u8>> {
    let url = validate(&request, Operation::Get)?;
    let mut response = client()?.get(url).send().await.map_err(|_| network())?;
    validate_status(response.status(), Operation::Get)?;
    if response.content_length().is_some_and(|length| length > MAX_BYTES as u64 || length == 0) {
        return Err(error("S3 encrypted snapshot size is outside the allowed range."));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| network())? {
        bounded_size(bytes.len().saturating_add(chunk.len()))?;
        bytes.extend_from_slice(&chunk);
    }
    bounded_size(bytes.len())?;
    if !envelope_valid(&bytes) {
        return Err(error("Expected an encrypted Paste3000 snapshot."));
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    const PUT_HEADERS: &str = "host%3Bif-none-match";
    const GET_HEADERS: &str = "host";
    const OBJECT: &str = "paste3000-27f616fe-73fc-411c-b43c-f88cd698d2ad.paste3000sync";

    fn fixture(method: Operation) -> S3Request {
        let date = chrono::Utc::now().format("%Y%m%dT%H%M%SZ").to_string();
        let day = &date[..8];
        let headers = match method {
            Operation::Put => PUT_HEADERS,
            Operation::Get => GET_HEADERS,
        };
        let signature = "0".repeat(64);
        S3Request { url: format!("https://paste-test.s3.us-east-1.amazonaws.com/{OBJECT}?X-Amz-Algorithm=AWS4-HMAC-SHA256&X-Amz-Credential=TESTONLY%2F{day}%2Fus-east-1%2Fs3%2Faws4_request&X-Amz-Date={date}&X-Amz-Expires=300&X-Amz-SignedHeaders={headers}&X-Amz-Signature={signature}") }
    }

    #[test]
    fn operation_and_preview_are_scoped() {
        let upload = fixture(Operation::Put);
        assert!(validate(&upload, Operation::Put).is_ok());
        assert!(validate(&upload, Operation::Get).is_err());
        assert_eq!(preview(&upload, Operation::Put).unwrap(), format!("https://paste-test.s3.us-east-1.amazonaws.com/{OBJECT}"));
        assert!(validate(&fixture(Operation::Get), Operation::Get).is_ok());
        let with_content_type = S3Request {
            url: upload.url.replace("host%3Bif-none-match", "content-type%3Bhost%3Bif-none-match"),
        };
        assert!(validate(&with_content_type, Operation::Put).is_ok());
    }

    #[test]
    fn reject_wrong_host_method_expiry_path_and_duplicates() {
        let valid = fixture(Operation::Put);
        for url in [
            valid.url.replace("https:", "http:"),
            valid.url.replace(".amazonaws.com", ".amazonaws.com.example.org"),
            valid.url.replace("paste-test.s3", "user@paste-test.s3"),
            valid.url.replace(".amazonaws.com/", ".amazonaws.com:444/"),
            valid.url.replace(OBJECT, "arbitrary.bin"),
            valid.url.replace(OBJECT, &format!("../{OBJECT}")),
            valid.url.replace("X-Amz-Expires=300", "X-Amz-Expires=3600"),
            valid.url.replace("X-Amz-SignedHeaders=host%3Bif-none-match", "X-Amz-SignedHeaders=host"),
            format!("{}&X-Amz-Expires=300", valid.url),
            format!("{}&acl=public-read", valid.url),
            format!("{}&x-id=GetObject", valid.url),
            format!("{}&X-Amz-Security-Token=secret%0a", valid.url),
            format!("{}#fragment", valid.url),
            valid.url.replace("%2Fs3%2F", "%2Fiam%2F"),
        ] {
            assert!(validate(&S3Request { url }, Operation::Put).is_err());
        }
    }

    #[test]
    fn strict_schema_and_safe_errors() {
        assert!(serde_json::from_str::<S3Request>(r#"{"url":"x","secret":"y"}"#).is_err());
        let error = validate(&S3Request { url: "https://example.org/?secret=NEVER_LOG".to_string() }, Operation::Put).unwrap_err();
        assert!(!error.to_string().contains("NEVER_LOG"));
    }

    #[tokio::test]
    async fn plaintext_cannot_reach_transport() {
        let result = put_snapshot(fixture(Operation::Put), b"synthetic-not-encrypted").await;
        assert_eq!(result.unwrap_err().to_string(), "Expected an encrypted Paste3000 snapshot.");
    }

    #[test]
    fn status_conflict_and_size_limits() {
        assert!(validate_status(reqwest::StatusCode::PRECONDITION_FAILED, Operation::Put).is_err());
        assert!(validate_status(reqwest::StatusCode::CONFLICT, Operation::Put).is_err());
        assert!(validate_status(reqwest::StatusCode::FOUND, Operation::Get).is_err());
        assert!(validate_status(reqwest::StatusCode::OK, Operation::Get).is_ok());
        assert!(bounded_size(MAX_BYTES).is_ok());
        assert!(bounded_size(MAX_BYTES + 1).is_err());
        assert!(bounded_size(0).is_err());
    }
}

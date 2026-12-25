//! Official cloud OCR protocol adapters. Manual only; caller must obtain explicit
//! native approval for the exact image, provider, destination and billable action,
//! verify source eligibility immediately before send, and never persist credentials.
use super::{layout, safe_text, Recognition, Word, MAX_BYTES, MAX_PIXELS, MAX_TEXT, MAX_WORDS};
use crate::core::{AppError, Result};
use base64::{engine::general_purpose::STANDARD, Engine as _};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};
use zeroize::{Zeroize, Zeroizing};

const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const BAIDU: &str = "aip.baidubce.com";
const GOOGLE: &str = "vision.googleapis.com";
const TENCENT: &str = "ocr.tencentcloudapi.com";
const ALIBABA: &str = "ocr-api.cn-hangzhou.aliyuncs.com";
const AZURE_SUFFIX: &str = ".cognitiveservices.azure.com";

#[derive(Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum CloudProvider {
    BaiduAccurate,
    GoogleVision,
    AzureRead,
    TencentAccurate,
    AlibabaGeneral,
}

// No Debug/Serialize: credentials are per invocation, never a saved settings value.
// Caller must not log raw IPC input. Zeroization of these owned strings is
// best effort; HTTP serialization and frontend/runtime may have transient copies.
#[derive(Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase", deny_unknown_fields)]
pub(crate) enum CloudCredentials {
    BaiduAccessToken { token: String },
    GoogleAccessToken { token: String, project: String },
    AzureSubscriptionKey { resource: String, key: String },
    TencentSecret { secret_id: String, secret_key: String, session_token: Option<String> },
    AlibabaSecret { access_key_id: String, access_key_secret: String, security_token: Option<String> },
}
impl Drop for CloudCredentials {
    fn drop(&mut self) {
        match self {
            Self::BaiduAccessToken { token } | Self::GoogleAccessToken { token, .. } => token.zeroize(),
            Self::AzureSubscriptionKey { key, .. } => key.zeroize(),
            Self::TencentSecret { secret_id, secret_key, session_token } => {
                secret_id.zeroize(); secret_key.zeroize(); session_token.zeroize();
            }
            Self::AlibabaSecret { access_key_id, access_key_secret, security_token } => {
                access_key_id.zeroize(); access_key_secret.zeroize(); security_token.zeroize();
            }
        }
    }
}

fn invalid() -> AppError {
    AppError::Clipboard("Cloud OCR returned invalid, sensitive or oversized data".into())
}
fn bad_credentials() -> AppError {
    AppError::Clipboard("Invalid cloud OCR provider, credential or resource".into())
}
fn oversized() -> AppError {
    AppError::Clipboard("Selected PNG exceeds this cloud OCR provider's size or dimension limit".into())
}
fn network() -> AppError {
    // Never expose reqwest::Error: it can contain a URL with the Baidu token.
    AppError::Clipboard("Cloud OCR connection failed or timed out; no automatic retry was made".into())
}
fn denied() -> AppError {
    AppError::Clipboard("Cloud OCR request rejected. Check provider permission, credential, account quota and image limits".into())
}
fn dns_label(value: &str) -> bool {
    !value.is_empty() && value.len() <= 63
        && value.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && value.as_bytes().last().is_some_and(u8::is_ascii_alphanumeric)
        && value.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}
fn printable_secret(value: &str) -> bool {
    !value.is_empty() && value.len() <= 4096 && value.bytes().all(|c| (0x21..=0x7e).contains(&c))
}
fn identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 128 && value.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// Exact non-secret destination for the caller's native confirmation UI. Azure
/// accepts a resource label, never a URL/path/suffix supplied by a caller.
pub(crate) fn destination(provider: CloudProvider, credentials: &CloudCredentials) -> Result<String> {
    let host = match (provider, credentials) {
        (CloudProvider::BaiduAccurate, CloudCredentials::BaiduAccessToken { token }) if printable_secret(token) => BAIDU.into(),
        (CloudProvider::GoogleVision, CloudCredentials::GoogleAccessToken { token, project })
            if printable_secret(token) && dns_label(project) => GOOGLE.into(),
        (CloudProvider::AzureRead, CloudCredentials::AzureSubscriptionKey { resource, key })
            if dns_label(resource) && printable_secret(key) => format!("{resource}{AZURE_SUFFIX}"),
        (CloudProvider::TencentAccurate, CloudCredentials::TencentSecret { secret_id, secret_key, session_token })
            if identifier(secret_id) && printable_secret(secret_key)
                && session_token.as_ref().is_none_or(|s| printable_secret(s)) => TENCENT.into(),
        (CloudProvider::AlibabaGeneral, CloudCredentials::AlibabaSecret { access_key_id, access_key_secret, security_token })
            if identifier(access_key_id) && printable_secret(access_key_secret)
                && security_token.as_ref().is_none_or(|s| printable_secret(s)) => ALIBABA.into(),
        _ => return Err(bad_credentials()),
    };
    Ok(host)
}

fn put_header(headers: &mut HeaderMap, name: &'static str, value: &str, sensitive: bool) -> Result<()> {
    let mut value = HeaderValue::from_str(value).map_err(|_| bad_credentials())?;
    value.set_sensitive(sensitive);
    headers.insert(HeaderName::from_static(name), value);
    Ok(())
}
fn hash(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(64);
    for byte in ring::digest::digest(&ring::digest::SHA256, bytes).as_ref() {
        let _ = write!(out, "{byte:02x}");
    }
    out
}
fn sign(key: &[u8], message: &[u8]) -> Zeroizing<Vec<u8>> {
    let key = ring::hmac::Key::new(ring::hmac::HMAC_SHA256, key);
    Zeroizing::new(ring::hmac::sign(&key, message).as_ref().to_vec())
}
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes { let _ = write!(out, "{byte:02x}"); }
    out
}

fn tc3_signature(id: &str, secret: &str, host: &str, action: &str,
    service: &str, timestamp: i64, date: &str, body: &[u8]) -> String {
    // Tencent TC3 canonicalization with the exact emitted content type and host.
    let signed = "content-type;host;x-tc-action";
    let canonical = format!("POST\n/\n\ncontent-type:application/json; charset=utf-8\nhost:{host}\nx-tc-action:{}\n\n{signed}\n{}", action.to_ascii_lowercase(), hash(body));
    let scope = format!("{date}/{service}/tc3_request");
    let to_sign = format!("TC3-HMAC-SHA256\n{timestamp}\n{scope}\n{}", hash(canonical.as_bytes()));
    let key = Zeroizing::new(format!("TC3{secret}"));
    let date_key = sign(key.as_bytes(), date.as_bytes());
    let service_key = sign(&date_key, service.as_bytes());
    let request_key = sign(&service_key, b"tc3_request");
    let signature = sign(&request_key, to_sign.as_bytes());
    format!("TC3-HMAC-SHA256 Credential={id}/{scope}, SignedHeaders={signed}, Signature={}", hex(&signature))
}
fn acs3_signature(id: &str, secret: &str, headers: &BTreeMap<&str, String>, body: &[u8]) -> String {
    // Signed header values must be exactly the same bytes as sent. BTreeMap
    // produces ASCII name ordering; all values constructed here are trim-free.
    let names = headers.keys().copied().collect::<Vec<_>>().join(";");
    let mut canonical_headers = Zeroizing::new(String::new());
    for (name, value) in headers { canonical_headers.push_str(&format!("{name}:{value}\n")); }
    let canonical = Zeroizing::new(format!("POST\n/\n\n{}\n{names}\n{}", canonical_headers.as_str(), hash(body)));
    let to_sign = format!("ACS3-HMAC-SHA256\n{}", hash(canonical.as_bytes()));
    let signature = sign(secret.as_bytes(), to_sign.as_bytes());
    format!("ACS3-HMAC-SHA256 Credential={id},SignedHeaders={names},Signature={}", hex(&signature))
}

/// Prepared request is opaque and deliberately not Debug/Clone/Serialize.
/// Only this module constructs URLs. Header secrets marked sensitive; Baidu
/// requires a token in its query, so no request or error may be logged.
pub(super) struct PreparedCloudRequest {
    provider: CloudProvider,
    url: Zeroizing<String>,
    headers: HeaderMap,
    body: Vec<u8>,
    width: u32,
    height: u32,
}
pub(super) fn prepare(provider: CloudProvider, credentials: CloudCredentials, bytes: Vec<u8>) -> Result<PreparedCloudRequest> {
    let host = destination(provider, &credentials)?;
    if bytes.is_empty() || bytes.len() > MAX_BYTES { return Err(oversized()); }
    let (width, height) = image::ImageReader::with_format(std::io::Cursor::new(&bytes), image::ImageFormat::Png)
        .into_dimensions().map_err(|_| oversized())?;
    if width == 0 || height == 0 || width > 4096 || height > 4096 || u64::from(width)*u64::from(height) > MAX_PIXELS {
        return Err(oversized());
    }
    let mut headers = HeaderMap::new();
    let (url, body) = match &credentials {
        CloudCredentials::BaiduAccessToken { token } => {
            // Conservative encoded request cap; never scale/crop without separate user review.
            if width < 15 || height < 15 || bytes.len() > 3 * 1024 * 1024 { return Err(oversized()); }
            let encoded = Zeroizing::new(STANDARD.encode(&bytes));
            let mut form = url::form_urlencoded::Serializer::new(String::new());
            form.append_pair("image", &encoded).append_pair("detect_direction", "false");
            let body = form.finish().into_bytes();
            if body.len() > 4 * 1024 * 1024 { return Err(oversized()); }
            let mut url = url::Url::parse("https://aip.baidubce.com/rest/2.0/ocr/v1/accurate").map_err(|_| bad_credentials())?;
            url.query_pairs_mut().append_pair("access_token", token);
            put_header(&mut headers, "content-type", "application/x-www-form-urlencoded", false)?;
            (url.to_string(), body)
        }
        CloudCredentials::GoogleAccessToken { token, project } => {
            if bytes.len() > 7 * 1024 * 1024 { return Err(oversized()); }
            let auth = Zeroizing::new(format!("Bearer {token}"));
            put_header(&mut headers, "authorization", &auth, true)?;
            put_header(&mut headers, "x-goog-user-project", project, false)?;
            put_header(&mut headers, "content-type", "application/json; charset=utf-8", false)?;
            let body = serde_json::to_vec(&json!({"requests":[{"image":{"content": STANDARD.encode(&bytes)},
                "features":[{"type":"DOCUMENT_TEXT_DETECTION"}]}]})).map_err(|_| invalid())?;
            if body.len() > 10 * 1024 * 1024 { return Err(oversized()); }
            ("https://vision.googleapis.com/v1/images:annotate".into(), body)
        }
        CloudCredentials::AzureSubscriptionKey { key, .. } => {
            put_header(&mut headers, "ocp-apim-subscription-key", key, true)?;
            put_header(&mut headers, "content-type", "application/octet-stream", false)?;
            (format!("https://{host}/computervision/imageanalysis:analyze?features=read&api-version=2024-02-01"), bytes)
        }
        CloudCredentials::TencentSecret { secret_id, secret_key, session_token } => {
            if bytes.len() > 7 * 1024 * 1024 { return Err(oversized()); }
            let body = serde_json::to_vec(&json!({"ImageBase64":STANDARD.encode(&bytes)})).map_err(|_| invalid())?;
            let now = chrono::Utc::now();
            let stamp = now.timestamp();
            let date = now.format("%Y-%m-%d").to_string();
            let auth = Zeroizing::new(tc3_signature(secret_id, secret_key, TENCENT, "GeneralAccurateOCR", "ocr", stamp, &date, &body));
            put_header(&mut headers, "content-type", "application/json; charset=utf-8", false)?;
            put_header(&mut headers, "host", TENCENT, false)?;
            put_header(&mut headers, "x-tc-action", "GeneralAccurateOCR", false)?;
            put_header(&mut headers, "x-tc-version", "2018-11-19", false)?;
            put_header(&mut headers, "x-tc-timestamp", &stamp.to_string(), false)?;
            put_header(&mut headers, "authorization", &auth, true)?;
            if let Some(token) = session_token { put_header(&mut headers, "x-tc-token", token, true)?; }
            (format!("https://{TENCENT}/"), body)
        }
        CloudCredentials::AlibabaSecret { access_key_id, access_key_secret, security_token } => {
            if bytes.len() > 5 * 1024 * 1024 { return Err(oversized()); }
            let mut signed = BTreeMap::from([
                ("host", ALIBABA.to_owned()), ("content-type", "application/octet-stream".to_owned()),
                ("x-acs-action", "RecognizeGeneral".to_owned()), ("x-acs-version", "2021-07-07".to_owned()),
                ("x-acs-date", chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()),
                ("x-acs-signature-nonce", uuid::Uuid::new_v4().simple().to_string()),
                ("x-acs-content-sha256", hash(&bytes)),
            ]);
            // STS token is also part of the signature.
            if let Some(token) = security_token { signed.insert("x-acs-security-token", token.clone()); }
            let auth = Zeroizing::new(acs3_signature(access_key_id, access_key_secret, &signed, &bytes));
            // Guard token copy on all paths.
            let token = signed.remove("x-acs-security-token").map(Zeroizing::new);
            for (name, value) in signed { put_header(&mut headers, name, &value, false)?; }
            if let Some(token) = token { put_header(&mut headers, "x-acs-security-token", &token, true)?; }
            put_header(&mut headers, "authorization", &auth, true)?;
            (format!("https://{ALIBABA}/"), bytes)
        }
    };
    Ok(PreparedCloudRequest { provider, url: Zeroizing::new(url), headers, body, width, height })
}

fn array(value: &Value) -> Result<&Vec<Value>> {
    value.as_array().filter(|a| a.len() <= MAX_WORDS).ok_or_else(invalid)
}
fn number(value: &Value) -> Result<f32> {
    value.as_f64().map(|n| n as f32).filter(|n| n.is_finite()).ok_or_else(invalid)
}
fn polygon(value: &Value, x: &str, y: &str, omit_zero: bool) -> Result<[f32;4]> {
    let mut rect = [f32::INFINITY, f32::INFINITY, f32::NEG_INFINITY, f32::NEG_INFINITY];
    let points = value.as_array().filter(|a| a.len() == 4).ok_or_else(invalid)?;
    for point in points {
        if !point.is_object() { return Err(invalid()); }
        // Google Vision omits x/y when the value is zero, per its OCR docs.
        let coordinate = |key: &str| if omit_zero && point.get(key).is_none() { Ok(0.0) } else { number(&point[key]) };
        let px = coordinate(x)?; let py = coordinate(y)?;
        rect[0] = rect[0].min(px); rect[1] = rect[1].min(py);
        rect[2] = rect[2].max(px); rect[3] = rect[3].max(py);
    }
    Ok(rect)
}
struct Document {
    width: u32,
    height: u32,
    bytes: usize,
    words: Vec<Word>,
}
impl Document {
    fn push(&mut self, text: &str, rect: [f32;4]) -> Result<()> {
        let [left, top, right, bottom] = rect;
        if self.words.len() >= MAX_WORDS || text.trim().is_empty()
            || text.len() > MAX_TEXT.saturating_sub(self.bytes)
            || text.chars().any(char::is_control)
            || rect.iter().any(|n| !n.is_finite())
            || left < 0.0 || top < 0.0 || right > self.width as f32 || bottom > self.height as f32
            || right <= left || bottom <= top { return Err(invalid()); }
        self.bytes += text.len();
        self.words.push(Word { text: text.to_owned(), x: left, y: top, width: right-left, height: bottom-top, tokens: Vec::new() });
        Ok(())
    }
    fn done(self) -> Result<Recognition> {
        let text = layout(&self.words);
        if !safe_text(&text) { return Err(invalid()); }
        // Also check source ordering: layout sorting must not hide a sensitive phrase.
        let source = self.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
        if !safe_text(&source) { return Err(invalid()); }
        Ok(Recognition { text, width: self.width, height: self.height, words: self.words })
    }
}
fn string(value: &Value) -> Result<&str> { value.as_str().ok_or_else(invalid) }
fn parse(provider: CloudProvider, body: &[u8], width: u32, height: u32) -> Result<Recognition> {
    if body.len() > MAX_RESPONSE { return Err(invalid()); }
    let data: Value = serde_json::from_slice(body).map_err(|_| invalid())?;
    let mut doc = Document { width, height, bytes: 0, words: Vec::new() };
    match provider {
        CloudProvider::BaiduAccurate => {
            if data.get("error_code").is_some() { return Err(denied()); }
            let results = array(&data["words_result"])?;
            if data["words_result_num"].as_u64() != Some(results.len() as u64) { return Err(invalid()); }
            for line in results {
                let loc = &line["location"];
                let x = number(&loc["left"])?; let y = number(&loc["top"])?;
                doc.push(string(&line["words"])?, [x,y,x+number(&loc["width"])?,y+number(&loc["height"])?])?;
            }
        }
        CloudProvider::GoogleVision => {
            let responses = array(&data["responses"])?;
            if responses.len() != 1 || responses[0].get("error").is_some() { return Err(denied()); }
            let full = &responses[0]["fullTextAnnotation"];
            if !safe_text(string(&full["text"])?) { return Err(invalid()); }
            let pages = array(&full["pages"])?;
            if pages.len() != 1 || pages[0]["width"].as_u64() != Some(u64::from(width))
                || pages[0]["height"].as_u64() != Some(u64::from(height)) { return Err(invalid()); }
            for block in array(&pages[0]["blocks"])? {
                for paragraph in array(&block["paragraphs"])? {
                    for word in array(&paragraph["words"])? {
                        let mut text = String::new();
                        for symbol in array(&word["symbols"])? {
                            let token = string(&symbol["text"])?;
                            if token.len() > MAX_TEXT.saturating_sub(text.len()) { return Err(invalid()); }
                            text.push_str(token);
                        }
                        doc.push(&text, polygon(&word["boundingBox"]["vertices"], "x","y",true)?)?;
                    }
                }
            }
        }
        CloudProvider::AzureRead => {
            if data.get("error").is_some() { return Err(denied()); }
            if data["metadata"]["width"].as_u64() != Some(u64::from(width))
                || data["metadata"]["height"].as_u64() != Some(u64::from(height)) { return Err(invalid()); }
            for block in array(&data["readResult"]["blocks"])? {
                for line in array(&block["lines"])? {
                    if !safe_text(string(&line["text"])?) { return Err(invalid()); }
                    for word in array(&line["words"])? {
                        doc.push(string(&word["text"])?, polygon(&word["boundingPolygon"],"x","y",false)?)?;
                    }
                }
            }
        }
        CloudProvider::TencentAccurate => {
            let result = &data["Response"];
            if result.get("Error").is_some() { return Err(denied()); }
            for line in array(&result["TextDetections"])? {
                // Polygon in source image, not ItemPolygon (deskewed image).
                doc.push(string(&line["DetectedText"])?, polygon(&line["Polygon"], "X","Y",false)?)?;
            }
        }
        CloudProvider::AlibabaGeneral => {
            if data.get("Code").is_some() { return Err(denied()); }
            let nested = string(&data["Data"])?;
            let result: Value = serde_json::from_str(nested).map_err(|_| invalid())?;
            // Ali's coordinates refer to processed dimensions: reject mismatch
            // rather than paint misaligned HTML over an unverified source.
            if result["width"].as_u64() != Some(u64::from(width))
                || result["height"].as_u64() != Some(u64::from(height))
                || result["orgWidth"].as_u64() != Some(u64::from(width))
                || result["orgHeight"].as_u64() != Some(u64::from(height)) { return Err(invalid()); }
            if !safe_text(string(&result["content"])?) { return Err(invalid()); }
            for line in array(&result["prism_wordsInfo"])? {
                doc.push(string(&line["word"])?, polygon(&line["pos"],"x","y",false)?)?;
            }
        }
    }
    doc.done()
}

/// Send exactly one user-reviewed PNG, no automatic retry or redirection. Never
/// called from capture/background. The caller rechecks eligibility before send
/// and after completion. There is no API accepting arbitrary remote URLs.
pub(super) async fn send(prepared: PreparedCloudRequest) -> Result<Recognition> {
    let PreparedCloudRequest { provider, url, headers, body, width, height } = prepared;
    if rustls::crypto::CryptoProvider::get_default().is_none() {
        let _ = rustls::crypto::ring::default_provider().install_default();
    }
    let client = reqwest::Client::builder().https_only(true).no_proxy()
        .redirect(reqwest::redirect::Policy::none()).retry(reqwest::retry::never())
        .connect_timeout(Duration::from_secs(5)).timeout(Duration::from_secs(45))
        .build().map_err(|_| network())?;
    let mut response = client.post(url.as_str()).headers(headers).body(body)
        .send().await.map_err(|_| network())?;
    if !response.status().is_success() { return Err(denied()); }
    if response.content_length().is_some_and(|n| n > MAX_RESPONSE as u64) { return Err(invalid()); }
    let mut payload = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|_| network())? {
        if chunk.len() > MAX_RESPONSE - payload.len() { return Err(invalid()); }
        payload.extend_from_slice(&chunk);
    }
    tauri::async_runtime::spawn_blocking(move || parse(provider, &payload, width, height))
        .await.map_err(|_| AppError::Clipboard("Cloud OCR worker stopped".into()))?
}

#[cfg(test)]
mod tests {
    use super::*;
    fn png() -> Vec<u8> {
        let mut data = std::io::Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(160,80).write_to(&mut data,image::ImageFormat::Png).unwrap();
        data.into_inner()
    }
    fn credentials(p: CloudProvider) -> CloudCredentials {
        match p {
            CloudProvider::BaiduAccurate => CloudCredentials::BaiduAccessToken {token:"fixture+token=".into()},
            CloudProvider::GoogleVision => CloudCredentials::GoogleAccessToken {token:"fixture-token".into(),project:"fixture-project".into()},
            CloudProvider::AzureRead => CloudCredentials::AzureSubscriptionKey {resource:"fixture-resource".into(),key:"fixture-key".into()},
            CloudProvider::TencentAccurate => CloudCredentials::TencentSecret {secret_id:"fixture-id".into(),secret_key:"fixture-secret".into(),session_token:Some("fixture-sts".into())},
            CloudProvider::AlibabaGeneral => CloudCredentials::AlibabaSecret {access_key_id:"fixture-id".into(),access_key_secret:"fixture-secret".into(),security_token:Some("fixture-sts".into())},
        }
    }
    #[test]
    fn wire_shapes_use_exact_approved_png_and_only_https_vendor_hosts() {
        let bytes = png();
        for p in [CloudProvider::BaiduAccurate,CloudProvider::GoogleVision,CloudProvider::AzureRead,CloudProvider::TencentAccurate,CloudProvider::AlibabaGeneral] {
            let host = destination(p,&credentials(p)).unwrap();
            let req = prepare(p,credentials(p),bytes.clone()).unwrap();
            let url = url::Url::parse(req.url.as_str()).unwrap();
            assert_eq!(url.scheme(),"https");
            assert_eq!(url.host_str(),Some(host.as_str()));
            assert_eq!(url.port(),None);
            assert_eq!(req.width,160);
            match p {
                CloudProvider::BaiduAccurate => {
                    let form: BTreeMap<_,_> = url::form_urlencoded::parse(&req.body).collect();
                    assert_eq!(STANDARD.decode(form.get("image").unwrap().as_bytes()).unwrap(),bytes);
                    assert_eq!(url.query_pairs().find(|(k,_)|k=="access_token").unwrap().1,"fixture+token=");
                }
                CloudProvider::GoogleVision => {
                    let val: Value = serde_json::from_slice(&req.body).unwrap();
                    assert_eq!(STANDARD.decode(val["requests"][0]["image"]["content"].as_str().unwrap()).unwrap(),bytes);
                    assert_eq!(val["requests"][0]["features"][0]["type"],"DOCUMENT_TEXT_DETECTION");
                    assert!(req.headers["authorization"].is_sensitive());
                }
                CloudProvider::AzureRead => {
                    assert_eq!(req.body,bytes);
                    assert!(req.headers["ocp-apim-subscription-key"].is_sensitive());
                }
                CloudProvider::TencentAccurate => {
                    let val: Value = serde_json::from_slice(&req.body).unwrap();
                    assert_eq!(STANDARD.decode(val["ImageBase64"].as_str().unwrap()).unwrap(),bytes);
                    assert_eq!(req.headers["x-tc-action"],"GeneralAccurateOCR");
                    assert!(req.headers["authorization"].is_sensitive());
                }
                CloudProvider::AlibabaGeneral => {
                    assert_eq!(req.body,bytes);
                    assert_eq!(req.headers["x-acs-action"],"RecognizeGeneral");
                    assert_eq!(req.headers["x-acs-content-sha256"].to_str().unwrap(),hash(&bytes));
                    assert!(req.headers["x-acs-security-token"].is_sensitive());
                }
            }
        }
    }
    #[test]
    fn denies_cross_provider_credentials_header_injection_and_arbitrary_endpoint() {
        for resource in ["foo.evil.test","foo/path","foo@evil","127.0.0.1","foo:123","foo%2e","-foo","foo-"] {
            assert!(destination(CloudProvider::AzureRead,&CloudCredentials::AzureSubscriptionKey {resource:resource.into(),key:"fake".into()}).is_err());
        }
        assert!(destination(CloudProvider::BaiduAccurate,&credentials(CloudProvider::GoogleVision)).is_err());
        assert!(destination(CloudProvider::GoogleVision,&CloudCredentials::GoogleAccessToken {token:"fake\r\nHost: evil".into(),project:"fixture-project".into()}).is_err());
        assert!(prepare(CloudProvider::BaiduAccurate,credentials(CloudProvider::BaiduAccurate),vec![0;32]).is_err());
    }
    #[test]
    fn fixed_signatures_match_independent_sha256_hmac_vectors() {
        let body = br#"{"ImageBase64":"AA=="}"#;
        let signed = tc3_signature("fixture-id","fixture-secret",TENCENT,"GeneralAccurateOCR","ocr",1700000000,"2023-11-14",body);
        assert!(signed.ends_with("Signature=c680b14fbf33a2ee46cd8483a372264d270053c14dd30091631d4972fde6669a"));
        let body = b"fixture-bytes";
        let headers = BTreeMap::from([
            ("host",ALIBABA.to_owned()),("content-type","application/octet-stream".to_owned()),
            ("x-acs-action","RecognizeGeneral".to_owned()),("x-acs-version","2021-07-07".to_owned()),
            ("x-acs-date","2023-11-14T22:13:20Z".to_owned()),("x-acs-signature-nonce","fixture-nonce".to_owned()),
            ("x-acs-content-sha256",hash(body)),("x-acs-security-token","fixture-sts".to_owned()),
        ]);
        let signed = acs3_signature("fixture-id","fixture-secret",&headers,body);
        assert!(signed.ends_with("Signature=e18a8059d7581db9e093fb8318ffaf5e3890080b21b016da45768888de65dc4a"));
    }

    #[test]
    fn fixtures_preserve_geometry_and_fail_closed() {
        let xy = json!([{"x":10,"y":10},{"x":30,"y":10},{"x":30,"y":20},{"x":10,"y":20}]);
        let txy = json!([{"X":10,"Y":10},{"X":30,"Y":10},{"X":30,"Y":20},{"X":10,"Y":20}]);
        let fixtures = [
            (CloudProvider::BaiduAccurate,json!({"words_result_num":1,"words_result":[{"words":"Box","location":{"left":10,"top":10,"width":20,"height":10}}]})),
            (CloudProvider::GoogleVision,json!({"responses":[{"fullTextAnnotation":{"text":"Box","pages":[{"width":160,"height":80,"blocks":[{"paragraphs":[{"words":[{"boundingBox":{"vertices":xy.clone()},"symbols":[{"text":"B"},{"text":"o"},{"text":"x"}]}]}]}]}]}}]})),
            (CloudProvider::AzureRead,json!({"metadata":{"width":160,"height":80},"readResult":{"blocks":[{"lines":[{"text":"Box","words":[{"text":"Box","boundingPolygon":xy.clone()}]}]}]}})),
            (CloudProvider::TencentAccurate,json!({"Response":{"TextDetections":[{"DetectedText":"Box","Polygon":txy}]}})),
            (CloudProvider::AlibabaGeneral,json!({"Data":json!({"content":"Box","width":160,"height":80,"orgWidth":160,"orgHeight":80,"prism_wordsInfo":[{"word":"Box","pos":xy}]}).to_string()})),
        ];
        for (provider, fixture) in fixtures {
            let result = parse(provider,fixture.to_string().as_bytes(),160,80).unwrap();
            assert_eq!(result.text,"Box");
            assert_eq!(result.words[0].x,10.0);
            assert!(parse(provider,b"{}",160,80).is_err());
            assert!(parse(provider,&vec![0;MAX_RESPONSE+1],160,80).is_err());
        }
        let secret = json!({"words_result_num":1,"words_result":[{"words":"password: test","location":{"left":10,"top":10,"width":20,"height":10}}]});
        assert!(parse(CloudProvider::BaiduAccurate,secret.to_string().as_bytes(),160,80).is_err());
        let bad = json!({"words_result_num":1,"words_result":[{"words":"Box","location":{"left":150,"top":10,"width":20,"height":10}}]});
        assert!(parse(CloudProvider::BaiduAccurate,bad.to_string().as_bytes(),160,80).is_err());
        assert_eq!(polygon(&json!([{},{"x":10},{"x":10,"y":10},{"y":10}]),"x","y",true).unwrap(),[0.,0.,10.,10.]);
    }
}

//! Official optional local PaddleOCR packs. No network, arbitrary command or image paths.
use super::{safe_text, Recognition, TokenBox, Word, MAX_BYTES, MAX_PIXELS, MAX_TEXT, MAX_WORDS};
use crate::core::{paths::bootstrap_dir, AppError, Result};
use ring::digest::{Context, SHA256};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File, OpenOptions},
    io::{self, Cursor, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{mpsc, Mutex, MutexGuard},
    thread,
    time::{Duration, Instant},
};
use tauri::AppHandle;
use tauri_plugin_dialog::DialogExt;
use zip::ZipArchive;

const WORKER: &str = "paste3000-ocr-paddle.exe";
const MANIFEST: &str = include_str!("../../../integrations/ocr-paddle/models.json");
const WORKER_DIGEST: &str = include_str!("../../../integrations/ocr-paddle/verified-worker-sha256.txt");
const TOKEN_WORKER_DIGEST: &str = include_str!("../../../integrations/ocr-paddle/verified-token-worker-sha256.txt");
const PLUGIN: &str = "official-paddle-ocr";
const MAX_ZIP: u64 = 96 * 1024 * 1024;
const MAX_WORKER: u64 = 64 * 1024 * 1024;
const MAX_DOC: u64 = 128 * 1024;
const MAX_OUT: usize = 512 * 1024 + 1;
const TIMEOUT: Duration = Duration::from_secs(90);
static LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum PaddlePreset {
    Tiny,
    Small,
}
impl PaddlePreset {
    const ALL: [Self; 2] = [Self::Tiny, Self::Small];
    fn name(self) -> &'static str {
        match self { Self::Tiny => "tiny", Self::Small => "small" }
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct PaddleStatus {
    pub trusted: bool,
    pub installed_presets: Vec<PaddlePreset>,
    pub present_presets: Vec<PaddlePreset>,
}

#[derive(Deserialize)]
struct Manifest {
    schema: u32,
    models: Vec<Model>,
}
#[derive(Deserialize)]
struct Model {
    preset: String,
    detector: String,
    recognizer: String,
    dictionary: String,
    files: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    sha256: String,
}
#[derive(Clone)]
struct Member {
    name: String,
    exact_size: Option<u64>,
    limit: u64,
    sha256: String,
}
fn fail(message: &str) -> AppError {
    AppError::Clipboard(message.into())
}
fn invalid() -> AppError {
    fail("Invalid or changed official PaddleOCR pack")
}
fn platform_digest(value: &'static str) -> Option<&'static str> {
    let s = value.trim();
    (cfg!(all(target_os = "windows", target_arch = "x86_64"))
        && s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
        && s.bytes().any(|b| b != b'0')).then_some(s)
}
// The capability belongs to the executable hash, not an untrusted ZIP or response.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WorkerKind {
    Legacy,
    TokenGeometry,
}
fn worker_kind(hash: &str) -> Option<WorkerKind> {
    if platform_digest(WORKER_DIGEST) == Some(hash) { Some(WorkerKind::Legacy) }
    else if platform_digest(TOKEN_WORKER_DIGEST) == Some(hash) { Some(WorkerKind::TokenGeometry) }
    else { None }
}
fn require_verified_platform() -> Result<()> {
    if platform_digest(WORKER_DIGEST).is_some() && platform_digest(TOKEN_WORKER_DIGEST).is_some() { Ok(()) }
    else { Err(fail("PaddleOCR worker is not verified for this version/platform")) }
}
fn lock() -> Result<MutexGuard<'static, ()>> {
    LOCK.try_lock().map_err(|_| fail("PaddleOCR installation or recognition is busy"))
}
fn manifest_members(preset: PaddlePreset, worker_sha: &str) -> Result<Vec<Member>> {
    let m: Manifest = serde_json::from_str(MANIFEST).map_err(|_| invalid())?;
    if m.schema != 1 { return Err(invalid()); }
    let model = m.models.into_iter().find(|m| m.preset == preset.name()).ok_or_else(invalid)?;
    if model.files.len() != 3 { return Err(invalid()); }
    let mut result = vec![Member { name: WORKER.into(), exact_size: None, limit: MAX_WORKER, sha256: worker_sha.to_lowercase() }];
    let mut unique = HashSet::new();
    for name in [&model.detector, &model.recognizer, &model.dictionary] {
        if !safe_component(name) || !unique.insert(name) { return Err(invalid()); }
        let a = model.files.iter().find(|f| &f.name == name).ok_or_else(invalid)?;
        if a.size == 0 || a.size > MAX_WORKER || a.sha256.len() != 64 || !a.sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(invalid());
        }
        result.push(Member { name: format!("models/{}/{name}", preset.name()), exact_size: Some(a.size), limit: a.size, sha256: a.sha256.to_lowercase() });
    }
    Ok(result)
}

fn safe_component(s: &str) -> bool {
    !s.is_empty() && s != "." && s != ".." && !s.ends_with('.')
        && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
}
fn safe_name(raw: &str) -> Result<String> {
    // Some Windows archive producers use backslash as the separator.
    let normalized = raw.replace('\\', "/");
    if !normalized.trim_end_matches('/').split('/').all(safe_component)
        || normalized.contains("//") { return Err(invalid()); }
    Ok(normalized)
}
fn harmless_doc(name: &str) -> bool {
    matches!(name,
        "README.md" | "models.json" | "notices/LICENSE" | "notices/NOTICE"
        | "notices/licenses-README.md" | "notices/licenses-amd-win-libm-MIT.txt"
        | "notices/licenses-dotnet-runtime-MIT.txt" | "notices/licenses-numpy.txt"
        | "notices/licenses-opencv-calipers.txt" | "notices/licenses-x86-simd-sort.txt")
}
fn expected_dir(name: &str, preset: PaddlePreset) -> bool {
    name == "models/" || name == "notices/" || name == format!("models/{}/", preset.name())
}

// Bound ZIP's central-directory count before allowing ZipArchive to allocate it.
// The official packs are single-disk, non-ZIP64 archives with no oversized directory.
fn preflight_zip(reader: &mut (impl Read + Seek), length: u64) -> Result<()> {
    if length < 22 || length > MAX_ZIP { return Err(invalid()); }
    let count = length.min(65_557) as usize;
    let offset = length - count as u64;
    reader.seek(SeekFrom::Start(offset)).map_err(|_| invalid())?;
    let mut tail = vec![0u8; count];
    reader.read_exact(&mut tail).map_err(|_| invalid())?;
    let i = (0..=(count - 22)).rev().find(|&i| {
        tail[i..i + 4] == [0x50, 0x4b, 0x05, 0x06]
            && i + 22 + u16::from_le_bytes([tail[i + 20], tail[i + 21]]) as usize == count
    }).ok_or_else(invalid)?;
    let u16at = |n| u16::from_le_bytes([tail[i+n],tail[i+n+1]]);
    let u32at = |n| u32::from_le_bytes([tail[i+n],tail[i+n+1],tail[i+n+2],tail[i+n+3]]);
    let entries = u16at(10);
    let size = u64::from(u32at(12));
    let start = u64::from(u32at(16));
    if u16at(4) != 0 || u16at(6) != 0 || u16at(8) != entries || !(1..=24).contains(&entries)
        || size > 64 * 1024 || start.checked_add(size) != Some(offset + i as u64) {
        return Err(invalid());
    }
    reader.seek(SeekFrom::Start(0)).map_err(|_| invalid())?;
    Ok(())
}
struct ZipMember {
    index: usize,
    size: u64,
    directory: bool,
}
fn inspect<R: Read + Seek>(archive: &mut ZipArchive<R>, worker_sha: &str) -> Result<(PaddlePreset, Vec<Member>, HashMap<String, ZipMember>)> {
    if archive.len() == 0 || archive.len() > 24 { return Err(invalid()); }
    let mut entries = HashMap::new();
    let mut casefold = HashSet::new();
    for index in 0..archive.len() {
        let entry = archive.by_index(index).map_err(|_| invalid())?;
        let name = safe_name(entry.name())?;
        let directory = name.ends_with('/');
        let mode = entry.unix_mode().unwrap_or(0) & 0o170000;
        if (directory && !matches!(mode, 0 | 0o040000)) || (!directory && !matches!(mode, 0 | 0o100000))
            || !casefold.insert(name.to_ascii_lowercase()) { return Err(invalid()); }
        entries.insert(name, ZipMember { index, size: entry.size(), directory });
    }
    let mut matched = None;
    for preset in PaddlePreset::ALL {
        let expected = manifest_members(preset, worker_sha)?;
        if !expected.iter().all(|e| entries.contains_key(&e.name)) { continue; }
        if matched.is_some() { return Err(invalid()); }
        for (name, entry) in &entries {
            if let Some(e) = expected.iter().find(|m| m.name == *name) {
                if entry.directory || entry.size == 0 || entry.size > e.limit
                    || e.exact_size.is_some_and(|size| entry.size != size) { return Err(invalid()); }
            } else if entry.directory && expected_dir(name, preset) {
                if entry.size != 0 { return Err(invalid()); }
            } else if harmless_doc(name) && !entry.directory {
                if entry.size > MAX_DOC { return Err(invalid()); }
            } else { return Err(invalid()); }
        }
        matched = Some((preset, expected));
    }
    let (preset, expected) = matched.ok_or_else(invalid)?;
    Ok((preset, expected, entries))
}

fn checked_meta(path: &Path, directory: bool) -> Result<fs::Metadata> {
    let m = fs::symlink_metadata(path).map_err(|_| invalid())?;
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 { return Err(invalid()); }
    }
    if m.file_type().is_symlink() || (if directory { !m.is_dir() } else { !m.is_file() }) {
        return Err(invalid());
    }
    Ok(m)
}
fn maybe_meta(path: &Path) -> Result<Option<fs::Metadata>> {
    match fs::symlink_metadata(path) {
        Ok(m) => Ok(Some(m)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(invalid()),
    }
}
// The app-controlled absolute bootstrap directory is the only path anchor.
fn checked_dirs(path: &Path, create: bool) -> Result<bool> {
    if !path.is_absolute() { return Err(invalid()); }
    let dirs: Vec<_> = path.ancestors().collect();
    for p in dirs.into_iter().rev() {
        if p.as_os_str().is_empty() { continue; }
        if maybe_meta(p)?.is_none() {
            if !create { return Ok(false); }
            fs::create_dir(p).map_err(|_| invalid())?;
        }
        checked_meta(p, true)?;
    }
    Ok(true)
}
fn plugin_root(app: &AppHandle) -> Result<PathBuf> {
    Ok(bootstrap_dir(app)?.join("plugins").join(PLUGIN))
}

fn sha_stream(mut reader: impl Read, mut writer: impl Write, limit: u64, exact: u64) -> Result<String> {
    let mut digest = Context::new(&SHA256);
    let mut buffer = [0u8; 64 * 1024];
    let mut count = 0u64;
    loop {
        let n = reader.read(&mut buffer).map_err(|_| invalid())?;
        if n == 0 { break; }
        count = count.checked_add(n as u64).ok_or_else(invalid)?;
        if count > limit || count > exact { return Err(invalid()); }
        digest.update(&buffer[..n]);
        writer.write_all(&buffer[..n]).map_err(|_| invalid())?;
    }
    if count != exact { return Err(invalid()); }
    Ok(digest.finish().as_ref().iter().map(|b| format!("{b:02x}")).collect::<Vec<_>>().concat())
}

fn stage_pack<R: Read + Seek>(mut archive: ZipArchive<R>, root: &Path, accept_worker: impl Fn(&str) -> bool) -> Result<PaddlePreset> {
    let (preset, expected, entries) = inspect(&mut archive, "")?;
    let dest = root.join(preset.name());
    if maybe_meta(&dest)?.is_some() {
        return Err(fail("PaddleOCR preset already exists; uninstall it before replacing"));
    }
    let stage = tempfile::Builder::new().prefix(".stage-").tempdir_in(root).map_err(|_| invalid())?;
    for member in &expected {
        let meta = entries.get(&member.name).ok_or_else(invalid)?;
        let mut input = archive.by_index(meta.index).map_err(|_| invalid())?;
        let path = stage.path().join(&member.name);
        let parent = path.parent().ok_or_else(invalid)?;
        fs::create_dir_all(parent).map_err(|_| invalid())?;
        let mut output = OpenOptions::new().create_new(true).write(true).open(path).map_err(|_| invalid())?;
        let hash = sha_stream(&mut input, &mut output, member.limit, meta.size)?;
        if if member.name == WORKER { !accept_worker(&hash) } else { hash != member.sha256 } {
            return Err(invalid());
        }
        output.sync_all().map_err(|_| invalid())?;
    }
    // No arbitrary ZIP extraction, no replacement, and only verified bytes are published.
    if maybe_meta(&dest)?.is_some() { return Err(invalid()); }
    fs::rename(stage.path(), &dest).map_err(|_| invalid())?;
    Ok(preset)
}

fn open_read_locked(path: &Path) -> Result<File> {
    checked_meta(path, false)?;
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        // FILE_SHARE_READ: keep exact asset readable for the child but deny write/delete.
        opts.share_mode(1).custom_flags(0x00200000);
    }
    let f = opts.open(path).map_err(|_| invalid())?;
    let m = f.metadata().map_err(|_| invalid())?;
    if !m.is_file() { return Err(invalid()); }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if m.file_attributes() & 0x400 != 0 { return Err(invalid()); }
    }
    Ok(f)
}

fn inventory(path: &Path) -> Result<HashSet<String>> {
    let mut names = HashSet::new();
    for entry in fs::read_dir(path).map_err(|_| invalid())? {
        let name = entry.map_err(|_| invalid())?.file_name().into_string().map_err(|_| invalid())?;
        if !safe_component(&name) || !names.insert(name) { return Err(invalid()); }
    }
    Ok(names)
}

// Reject unexpected directory contents: no DLLs, scripts, extra ONNX data or arbitrary trees.
fn verify_shape(dir: &Path, preset: PaddlePreset, expected: &[Member]) -> Result<()> {
    checked_meta(dir, true)?;
    let models = dir.join("models");
    let data = models.join(preset.name());
    checked_meta(&models, true)?;
    checked_meta(&data, true)?;
    let expected_top: HashSet<String> = HashSet::from([WORKER.into(), "models".into()]);
    if inventory(dir)? != expected_top || inventory(&models)? != HashSet::<String>::from([preset.name().into()]) {
        return Err(invalid());
    }
    let files: HashSet<_> = expected.iter().skip(1).map(|m| m.name.rsplit('/').next().unwrap_or("").to_string()).collect();
    if inventory(&data)? != files { return Err(invalid()); }
    for m in expected { checked_meta(&dir.join(&m.name), false)?; }
    Ok(())
}

fn verify_installed(dir: &Path, preset: PaddlePreset) -> Result<(WorkerKind, Vec<File>)> {
    if !checked_dirs(dir, false)? { return Err(invalid()); }
    let expected = manifest_members(preset, "")?;
    verify_shape(dir, preset, &expected)?;
    let mut locks = Vec::new();
    let mut kind = None;
    for member in &expected {
        let mut f = open_read_locked(&dir.join(&member.name))?;
        let len = f.metadata().map_err(|_| invalid())?.len();
        if len == 0 || len > member.limit || member.exact_size.is_some_and(|n| n != len) {
            return Err(invalid());
        }
        let hash = sha_stream(&mut f, io::sink(), member.limit, len)?;
        if member.name == WORKER { kind = Some(worker_kind(&hash).ok_or_else(invalid)?); }
        else if hash != member.sha256 { return Err(invalid()); }
        locks.push(f);
    }
    Ok((kind.ok_or_else(invalid)?, locks))
}

fn inspect_status(root: &Path) -> Result<PaddleStatus> {
    let _guard = lock()?;
    let mut status = PaddleStatus { trusted: require_verified_platform().is_ok(), installed_presets: Vec::new(), present_presets: Vec::new() };
    if !checked_dirs(root, false)? { return Ok(status); }
    for preset in PaddlePreset::ALL {
        let path = root.join(preset.name());
        if maybe_meta(&path)?.is_some() {
            status.present_presets.push(preset);
            if status.trusted && verify_installed(&path, preset).is_ok() {
                status.installed_presets.push(preset);
            }
        }
    }
    Ok(status)
}
pub(crate) async fn status(app: &AppHandle) -> Result<PaddleStatus> {
    let root = plugin_root(app)?;
    tauri::async_runtime::spawn_blocking(move || inspect_status(&root))
        .await.map_err(|_| invalid())?
}

pub(crate) async fn install(app: AppHandle) -> Result<Option<PaddlePreset>> {
    require_verified_platform()?;
    let root = plugin_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = lock()?;
        let Some(file) = app.dialog().file().add_filter("Official PaddleOCR ZIP", &["zip"]).blocking_pick_file() else { return Ok(None); };
        let path = file.into_path().map_err(|_| invalid())?;
        if path.extension().and_then(|s| s.to_str()).is_none_or(|s| !s.eq_ignore_ascii_case("zip")) { return Err(invalid()); }
        let mut f = open_read_locked(&path)?;
        let size = f.metadata().map_err(|_| invalid())?.len();
        if size == 0 || size > MAX_ZIP { return Err(invalid()); }
        preflight_zip(&mut f, size)?;
        let mut archive = ZipArchive::new(f).map_err(|_| invalid())?;
        if inspect(&mut archive, "")?.0 != PaddlePreset::Small {
            return Err(fail("Only the verified Small model pack is supported in this version"));
        }
        checked_dirs(&root, true)?;
        stage_pack(archive, &root, |hash| worker_kind(hash).is_some()).map(Some)
    }).await.map_err(|_| invalid())?
}

fn uninstall_owned(root: &Path, preset: PaddlePreset) -> Result<bool> {
    let _guard = lock()?;
    if !checked_dirs(root, false)? { return Ok(false); }
    let path = root.join(preset.name());
    if maybe_meta(&path)?.is_none() { return Ok(false); }
    // Do not require the current digest to remove a previous version's files.
    let expected = manifest_members(preset, "")?;
    // Inspect every existing entry first. Missing/modified ordinary known files are removable;
    // links, unexpected entries and redirected directories are not followed or deleted.
    checked_meta(&path, true)?;
    let models = path.join("models");
    let data = models.join(preset.name());
    let top: HashSet<String> = HashSet::from([WORKER.into(), "models".into()]);
    if !inventory(&path)?.is_subset(&top) { return Err(invalid()); }
    if maybe_meta(&models)?.is_some() {
        checked_meta(&models, true)?;
        if !inventory(&models)?.is_subset(&HashSet::<String>::from([preset.name().into()])) { return Err(invalid()); }
    }
    if maybe_meta(&data)?.is_some() {
        checked_meta(&data, true)?;
        let allowed: HashSet<_> = expected.iter().skip(1).map(|m| m.name.rsplit('/').next().unwrap_or("").to_string()).collect();
        if !inventory(&data)?.is_subset(&allowed) { return Err(invalid()); }
    }
    let mut existing = Vec::new();
    for member in &expected {
        let file = path.join(&member.name);
        if maybe_meta(&file)?.is_some() { checked_meta(&file, false)?; existing.push(file); }
    }
    for file in existing { fs::remove_file(file).map_err(|_| invalid())?; }
    for dir in [&data, &models, &path] {
        if maybe_meta(dir)?.is_some() { fs::remove_dir(dir).map_err(|_| invalid())?; }
    }
    Ok(true)
}
pub(crate) async fn uninstall(app: AppHandle, preset: PaddlePreset) -> Result<bool> {
    let root = plugin_root(&app)?;
    tauri::async_runtime::spawn_blocking(move || uninstall_owned(&root, preset))
        .await.map_err(|_| invalid())?
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerToken {
    text: String,
    score: f32,
    points: [[f32; 2]; 4],
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerWord {
    text: String,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    confidence: f32,
    #[serde(default)]
    tokens: Option<Vec<WorkerToken>>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WorkerResponse {
    version: u32,
    text: String,
    width: u32,
    height: u32,
    words: Vec<WorkerWord>,
    #[serde(default)]
    token_geometry: Option<String>,
}
#[cfg(test)]
fn parse_response(bytes: &[u8], width: u32, height: u32) -> Result<Recognition> {
    parse_response_mode(bytes,width,height,false)
}
fn parse_response_mode(bytes: &[u8], width: u32, height: u32, capture_tokens: bool) -> Result<Recognition> {
    if bytes.len() > MAX_OUT { return Err(invalid()); }
    let response: WorkerResponse = serde_json::from_slice(bytes).map_err(|_| invalid())?;
    if response.version != 1 || response.width != width || response.height != height
        || response.words.len() > MAX_WORDS || !safe_text(&response.text) { return Err(invalid()); }
    let allow_tokens = match (capture_tokens, response.token_geometry.as_deref()) {
        (false, None) | (true, Some("line-fallback")) => false,
        (true, Some("ctc-estimate")) => true,
        _ => return Err(invalid()),
    };
    let mut token_total = 0usize;
    let mut combined = String::new();
    let mut words = Vec::new();
    for w in response.words {
        if w.text.trim().is_empty() || w.text.chars().any(char::is_control)
            || ![w.x,w.y,w.width,w.height,w.confidence].iter().all(|v| v.is_finite())
            || w.x < 0.0 || w.y < 0.0 || w.width <= 0.0 || w.height <= 0.0
            || !(0.5..=1.0).contains(&w.confidence)
            || w.x + w.width > width as f32 + 0.01 || w.y + w.height > height as f32 + 0.01 {
            return Err(invalid());
        }
        if combined.len().saturating_add(w.text.len()).saturating_add(1) > MAX_TEXT { return Err(invalid()); }
        if !combined.is_empty() { combined.push('\n'); }
        combined.push_str(&w.text);
        let mut tokens = Vec::new();
        if let Some(raw) = w.tokens {
            if !allow_tokens || raw.is_empty() || raw.len() > 4096usize.saturating_sub(token_total) {
                return Err(invalid());
            }
            token_total += raw.len();
            let mut token_text = String::new();
            for t in raw {
                if t.text.is_empty() || t.text.len() > 64 || t.text.chars().any(char::is_control)
                    || !t.score.is_finite() || !(0.0..=1.0).contains(&t.score)
                    || t.points.iter().any(|p| !p[0].is_finite() || !p[1].is_finite()
                        || p[0] < 0.0 || p[1] < 0.0 || p[0] > width as f32 || p[1] > height as f32)
                    || token_text.len().saturating_add(t.text.len()) > w.text.len() {
                    return Err(invalid());
                }
                // Reject collapsed or non-convex quads (including crossed edges).
                let mut sign = 0.0f32;
                for i in 0..4 {
                    let (a,b,c) = (t.points[i], t.points[(i+1)%4], t.points[(i+2)%4]);
                    let cross = (b[0]-a[0])*(c[1]-b[1])-(b[1]-a[1])*(c[0]-b[0]);
                    if cross.abs() <= 0.0001 || (sign != 0.0 && cross.signum() != sign) { return Err(invalid()); }
                    sign = cross.signum();
                }
                token_text.push_str(&t.text);
                tokens.push(TokenBox { text: t.text, points: t.points });
            }
            if token_text != w.text { return Err(invalid()); }
        }
        words.push(Word { text: w.text, x: w.x, y: w.y, width: w.width, height: w.height, tokens });
    }
    if combined != response.text || !safe_text(&combined) { return Err(invalid()); }
    Ok(Recognition { text: combined, width, height, words })
}
struct KillChild(Child);
impl Drop for KillChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Call from spawn_blocking after the host has reviewed the exact selected image.
/// Bounded one-shot subprocess, with no shell, URL, customer-controlled path or inherited stdin.
pub(super) fn recognize(app: &AppHandle, preset: PaddlePreset, png: Vec<u8>, capture_tokens: bool) -> Result<Recognition> {
    recognize_at_mode(&plugin_root(app)?, preset, png, capture_tokens)
}

#[cfg(test)]
fn recognize_at(plugin_dir: &Path, preset: PaddlePreset, png: Vec<u8>) -> Result<Recognition> {
    recognize_at_mode(plugin_dir, preset, png, false)
}
fn recognize_at_mode(plugin_dir: &Path, preset: PaddlePreset, png: Vec<u8>, capture_tokens: bool) -> Result<Recognition> {
    require_verified_platform()?;
    let _guard = lock()?;
    if png.len() > MAX_BYTES || !png.starts_with(b"\x89PNG\r\n\x1a\n") { return Err(invalid()); }
    let (w, h) = image::ImageReader::with_format(Cursor::new(&png), image::ImageFormat::Png)
        .into_dimensions().map_err(|_| invalid())?;
    if w == 0 || h == 0 || w > 4096 || h > 4096 || u64::from(w) * u64::from(h) > MAX_PIXELS { return Err(invalid()); }
    let root = plugin_dir.join(preset.name());
    let (kind, _asset_locks) = verify_installed(&root, preset)?;
    let capture_tokens = capture_tokens && kind == WorkerKind::TokenGeometry;
    let mut command = Command::new(root.join(WORKER));
    command.arg(preset.name());
    if capture_tokens { command.arg("--token-geometry"); }
    command.current_dir(&root).env_clear()
        .stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Some(system_root) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", system_root);
        }
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let mut child = KillChild(command.spawn().map_err(|_| fail("PaddleOCR worker failed to start"))?);
    let mut stdin = child.0.stdin.take().ok_or_else(invalid)?;
    let stdout = child.0.stdout.take().ok_or_else(invalid)?;
    let (input_tx, input_rx) = mpsc::channel();
    let (output_tx, output_rx) = mpsc::channel();
    thread::spawn(move || {
        let result = stdin.write_all(&png);
        drop(stdin);
        let _ = input_tx.send(result);
    });
    thread::spawn(move || {
        let mut bytes = Vec::new();
        let result = stdout.take((MAX_OUT + 1) as u64).read_to_end(&mut bytes).map(|_| bytes);
        let _ = output_tx.send(result);
    });
    let start = Instant::now();
    loop {
        if let Some(exit) = child.0.try_wait().map_err(|_| invalid())? {
            if !exit.success() { return Err(fail("PaddleOCR worker could not recognize the image")); }
            break;
        }
        if start.elapsed() >= TIMEOUT {
            return Err(fail("PaddleOCR recognition timed out"));
        }
        thread::sleep(Duration::from_millis(25));
    }
    let time_left = || TIMEOUT.saturating_sub(start.elapsed());
    input_rx.recv_timeout(time_left()).map_err(|_| invalid())?.map_err(|_| invalid())?;
    let bytes = output_rx.recv_timeout(time_left()).map_err(|_| invalid())?.map_err(|_| invalid())?;
    parse_response_mode(&bytes, w, h, capture_tokens)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::{write::SimpleFileOptions, ZipWriter};
    fn small_archive(names: &[&str]) -> ZipArchive<Cursor<Vec<u8>>> {
        let mut z = ZipWriter::new(Cursor::new(Vec::new()));
        for name in names {
            z.start_file(*name, SimpleFileOptions::default()).unwrap();
            z.write_all(b"fixture").unwrap();
        }
        ZipArchive::new(z.finish().unwrap()).unwrap()
    }

    #[cfg(all(target_os = "windows", target_arch = "x86_64"))]
    #[test]
    #[ignore = "requires verified pack artifact and disposable Windows guest"]
    fn verified_small_pack_guest_install_recognize_uninstall() {
        assert_eq!(std::env::var("GITHUB_ACTIONS").as_deref(), Ok("true"));
        assert_eq!(std::env::var("RUNNER_ENVIRONMENT").as_deref(), Ok("github-hosted"));
        assert_eq!(std::env::var("RUNNER_OS").as_deref(), Ok("Windows"));
        let pack = std::env::var_os("PASTE3000_TEST_PADDLE_PACK").expect("verified CI pack");
        let fixture = std::env::var_os("PASTE3000_TEST_PADDLE_FIXTURE").expect("generated fixture");
        let mut file = open_read_locked(Path::new(&pack)).unwrap();
        let size = file.metadata().unwrap().len();
        preflight_zip(&mut file, size).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        let plugin = tmp.path().join("plugin");
        fs::create_dir(&plugin).unwrap();
        let expected = if std::env::var("PASTE3000_TEST_PADDLE_TOKEN_PACK").as_deref() == Ok("1") { WorkerKind::TokenGeometry } else { WorkerKind::Legacy };
        assert_eq!(stage_pack(ZipArchive::new(file).unwrap(), &plugin, |hash| worker_kind(hash) == Some(expected)).unwrap(), PaddlePreset::Small);
        assert_eq!(inspect_status(&plugin).unwrap().installed_presets, vec![PaddlePreset::Small]);
        let png = fs::read(fixture).unwrap();
        for capture in [false,true] {
            let result = recognize_at_mode(&plugin, PaddlePreset::Small, png.clone(),capture).unwrap();
            let text = result.text.split_whitespace().collect::<Vec<_>>().join(" ").to_uppercase();
            assert!(text.contains("SAMPLE 42") && text.contains("NAME BOX"), "{text}");
            let has_tokens=result.words.iter().any(|w| !w.tokens.is_empty());
            assert_eq!(has_tokens,capture && expected == WorkerKind::TokenGeometry);
            if has_tokens {
                let mut spans=super::super::image_selection_spans(&result).unwrap();
                assert!(spans.iter().any(|s| s.token_geometry), "fixture has no usable horizontal token geometry");
                let model=super::super::selection_model(&spans,result.width,result.height,super::super::OcrProvider::PaddleV6).unwrap();
                let last=spans.len()-1;
                let selected=model.select(paste3000_core::image_text::TextAnchor{span:0,boundary:0},paste3000_core::image_text::TextAnchor{span:last,boundary:model.span_grapheme_count(last).unwrap()}).unwrap();
                assert!(selected.text.contains("SAMPLE 42") && selected.text.contains("NAME BOX"));
                // Only the disposable guest test writes this synthetic fixture.
                if let Some(path) = std::env::var_os("PASTE3000_TEST_PADDLE_SELECTION_REPORT") {
                    for (i, span) in spans.iter_mut().enumerate() {
                        span.grapheme_count = model.span_grapheme_count(i).unwrap();
                    }
                    let precision = if spans.iter().all(|s| s.token_geometry) { "token" } else { "mixed" };
                    let report=serde_json::json!({
                        "width":result.width, "height":result.height,
                        "precision":precision, "spans":spans, "fullText":selected.text,
                        "scope":"actual host OCR model and selected synthetic sample; no native GUI or user clipboard"
                    });
                    fs::write(path,serde_json::to_vec_pretty(&report).unwrap()).unwrap();
                }
            }
        }
        assert!(recognize_at(&plugin, PaddlePreset::Small, vec![1, 2, 3]).is_err());
        assert!(uninstall_owned(&plugin, PaddlePreset::Small).unwrap());
        assert!(inspect_status(&plugin).unwrap().present_presets.is_empty());
        assert!(recognize_at(&plugin, PaddlePreset::Small, png).is_err());
    }

    #[test]
    fn malformed_pack_never_selects_names() {
        for name in ["../outside.exe", "/root", "C:/drive", "models//tiny", "models\\..\\a", "x."] {
            assert!(safe_name(name).is_err(), "{name}");
        }
        // Missing model files must fail, even when the worker filename is correct.
        let mut z = small_archive(&[WORKER]);
        assert!(inspect(&mut z, "").is_err());
        let mut z = small_archive(&[WORKER, "PASTE3000-OCR-PADDLE.EXE"]);
        assert!(inspect(&mut z, "").is_err());
        let mut z = small_archive(&["../outside.exe"]);
        assert!(inspect(&mut z, "").is_err());
    }

    #[test]
    fn all_model_files_are_exact_and_bounded() {
        for preset in PaddlePreset::ALL {
            let members = manifest_members(preset, "").unwrap();
            assert_eq!(members.len(), 4);
            for m in members.iter().skip(1) {
                assert!(m.name.starts_with(&format!("models/{}/", preset.name())));
                assert!(m.exact_size.is_some() && m.sha256.len() == 64);
            }
        }
        assert!(sha_stream(Cursor::new(b"abc"), io::sink(), 3, 2).is_err());
        assert!(sha_stream(Cursor::new(b"abc"), io::sink(), 3, 3).is_ok());
    }

    #[test]
    fn preflight_rejects_impossible_central_directory_before_zip_parser() {
        let archive = small_archive(&[WORKER]);
        let cursor = archive.into_inner();
        let mut bytes = cursor.into_inner();
        let len = bytes.len();
        assert!(preflight_zip(&mut Cursor::new(&bytes),len as u64).is_ok());
        // Last EOCD entry counts on a no-comment fixture: force ZIP64 count.
        bytes[len-12] = 0xff; bytes[len-11] = 0xff;
        assert!(preflight_zip(&mut Cursor::new(&bytes),len as u64).is_err());
    }

    #[test]
    fn uninstall_known_partial_pack_but_keep_unexpected_files() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("tiny");
        fs::create_dir(&path).unwrap();
        fs::write(path.join(WORKER), b"modified").unwrap();
        fs::write(path.join("other.txt"), b"not a plugin file").unwrap();
        assert!(uninstall_owned(tmp.path(), PaddlePreset::Tiny).is_err());
        assert!(path.join(WORKER).is_file());
        assert!(path.join("other.txt").is_file());
        fs::remove_file(path.join("other.txt")).unwrap();
        assert!(uninstall_owned(tmp.path(), PaddlePreset::Tiny).unwrap());
        assert!(!path.exists());
    }
    #[test]
    fn hash_failure_leaves_no_installed_or_staging_files() {
        let worker = b"synthetic test worker, never executed";
        let worker_sha = sha_stream(Cursor::new(worker), io::sink(), worker.len() as u64, worker.len() as u64).unwrap();
        let members = manifest_members(PaddlePreset::Tiny, &worker_sha).unwrap();
        let opts = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        let mut z = ZipWriter::new(Cursor::new(Vec::new()));
        for member in &members {
            z.start_file(&member.name, opts).unwrap();
            if let Some(len) = member.exact_size {
                // Correct length but incorrect digest: streaming extraction must fail.
                let zeros = [0u8; 65536];
                let mut left = len;
                while left > 0 {
                    let n = left.min(zeros.len() as u64) as usize;
                    z.write_all(&zeros[..n]).unwrap();
                    left -= n as u64;
                }
            } else {
                z.write_all(worker).unwrap();
            }
        }
        let mut cursor = z.finish().unwrap();
        let length = cursor.get_ref().len() as u64;
        preflight_zip(&mut cursor, length).unwrap();
        let archive = ZipArchive::new(cursor).unwrap();
        let tmp = tempfile::tempdir().unwrap();
        assert!(stage_pack(archive, tmp.path(), |hash| hash == worker_sha).is_err());
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(),0);
    }
    #[test]
    fn token_mode_requires_matching_text_and_bounded_convex_geometry() {
        let raw = r#"{"version":1,"text":"AB","width":20,"height":30,"words":[{"text":"AB","x":0,"y":0,"width":18,"height":12,"confidence":0.9,"tokens":[{"text":"A","score":0.9,"points":[[0,0],[4,0],[4,12],[0,12]]},{"text":"B","score":0.8,"points":[[4,0],[18,0],[18,12],[4,12]]}]}],"token_geometry":"ctc-estimate"}"#;
        assert!(parse_response(raw.as_bytes(),20,30).is_err());
        let valid=parse_response_mode(raw.as_bytes(),20,30,true).unwrap();
        assert_eq!(valid.words[0].tokens.len(),2);
        for bad in [raw.replace(r#""text":"B""#,r#""text":"C""#), raw.replace("[18,12]","[21,12]"), raw.replace("[4,12]","[0,0]"),raw.replace("ctc-estimate","line-fallback"),raw.replace("ctc-estimate","unknown"), raw.replace("0.8","1.8")] {
            assert!(parse_response_mode(bad.as_bytes(),20,30,true).is_err());
        }
        let legacy=br#"{"version":1,"text":"AB","width":20,"height":30,"words":[{"text":"AB","x":0,"y":0,"width":18,"height":12,"confidence":0.9}]}"#;
        assert!(parse_response_mode(legacy,20,30,true).is_err());
    }
    #[test]
    fn strict_worker_response_geometry_and_text() {
        let valid = br#"{"version":1,"text":"hello world","width":20,"height":30,"words":[{"text":"hello world","x":0,"y":0,"width":18,"height":12,"confidence":0.9}]}"#;
        assert!(parse_response(valid,20,30).is_ok());
        assert!(parse_response(valid,21,30).is_err());
        let wrong = br#"{"version":1,"text":"hello","width":20,"height":30,"words":[{"text":"hello","x":1,"y":0,"width":30,"height":12,"confidence":0.9}]}"#;
        assert!(parse_response(wrong,20,30).is_err());
        let sensitive = br#"{"version":1,"text":"verification code 123456","width":20,"height":30,"words":[{"text":"verification code 123456","x":0,"y":0,"width":18,"height":12,"confidence":0.9}]}"#;
        assert!(parse_response(sensitive,20,30).is_err());
    }
}

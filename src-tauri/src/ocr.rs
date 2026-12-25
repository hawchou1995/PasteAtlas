//! Local OCR for new eligible images. Bounded queue, no network or external executable.

use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use crate::clipboard::{contains_secret, ImageStore};
use crate::core::{AppError, Result};
use crate::db::{items::{find_item_by_id, save_image_ocr_text}, models::ClipboardKind, DatabaseState};
use crate::settings::SettingsStore;

const MAX_BYTES: usize = 12 * 1024 * 1024;
const MAX_PIXELS: u64 = 12_000_000;
const MAX_TEXT: usize = 16 * 1024;
#[cfg(any(target_os = "windows", test))]
const MAX_WORDS: usize = 2_000;
const MAX_PENDING: usize = 3;
static PENDING: AtomicUsize = AtomicUsize::new(0);
static SERIAL: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

#[cfg(any(target_os = "windows", test))]
#[derive(Clone)]
struct Word {
    text: String,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

#[cfg(any(target_os = "windows", test))]
fn layout(mut words: Vec<Word>) -> String {
    words.retain(|w| !w.text.trim().is_empty() && [w.x, w.y, w.width, w.height].iter().all(|v| v.is_finite()) && w.height > 0.0 && w.width > 0.0);
    words.sort_by(|a, b| (a.y + a.height / 2.0).total_cmp(&(b.y + b.height / 2.0)));
    let mut rows: Vec<Vec<Word>> = Vec::new();
    for w in words.into_iter().take(MAX_WORDS) {
        if let Some(row) = rows.last_mut() {
            let first = &row[0];
            if (first.y + first.height / 2.0 - w.y - w.height / 2.0).abs() <= 0.45 * first.height.min(w.height) {
                row.push(w);
                continue;
            }
        }
        rows.push(vec![w]);
    }
    rows.into_iter().map(|mut row| {
        row.sort_by(|a, b| a.x.total_cmp(&b.x));
        let mut text = String::new();
        for (i, w) in row.iter().enumerate() {
            if i > 0 {
                let prev = &row[i - 1];
                let gap = w.x - prev.x - prev.width;
                text.push(if gap > 1.2 * w.height.max(prev.height) { '\t' } else { ' ' });
            }
            text.push_str(&w.text.replace(['\t', '\r', '\n'], " "));
        }
        text
    }).collect::<Vec<_>>().join("\n")
}

fn safe_text(text: &str) -> bool {
    if text.trim().is_empty() || text.len() > MAX_TEXT { return false; }
    let lower = text.to_lowercase();
    let joined: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let compact = joined.to_lowercase();
    !contains_secret(text) && !contains_secret(&joined)
        && !["验证码", "动态口令", "一次性密码", "登录码", "密码", "verification code", "one-time password", "security code", "passcode", "password", "otp"].iter().any(|term| lower.contains(*term) || compact.contains(term.replace(' ', "").as_str()))
        && !(compact.chars().all(|c| c.is_ascii_digit()) && (4..=8).contains(&compact.len()))
}

struct Reservation;
impl Reservation {
    fn new() -> Result<Self> {
        PENDING.fetch_update(Ordering::AcqRel, Ordering::Relaxed, |n| (n < MAX_PENDING).then_some(n + 1))
            .map_err(|_| AppError::Clipboard("OCR queue is busy; try again later.".into()))?;
        Ok(Self)
    }
}
impl Drop for Reservation {
    fn drop(&mut self) {
        PENDING.fetch_sub(1, Ordering::AcqRel);
    }
}

fn enabled(app: &AppHandle) -> bool {
    app.try_state::<SettingsStore>().is_some_and(|s| { let capture = s.snapshot().clipboard.capture; capture.image && capture.image_ocr })
}

fn source_allowed(app: &AppHandle, source: Option<&str>) -> bool {
    if !enabled(app) { return false; }
    let filters = app.state::<SettingsStore>().snapshot().clipboard.filters;
    !source.is_some_and(|source| filters.excluded_app_ids.iter().any(|id| id == source))
}

/// Only called for newly inserted image records. Full queue drops requests instead of blocking capture.
pub fn enqueue(app: &AppHandle, id: String) {
    if !cfg!(target_os = "windows") || !enabled(app) { return; }
    let Ok(reservation) = Reservation::new() else { return; };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Give capture/UI a head start. The bounded queue is single flight.
        tokio::time::sleep(Duration::from_millis(350)).await;
        let _ = run(app, id, reservation).await;
    });
}

/// Explicit retry/read from clipboard window only; never accepts paths or arbitrary commands.
pub async fn recognize(app: AppHandle, id: String) -> Result<String> {
    run(app, id, Reservation::new()?).await
}

async fn run(app: AppHandle, id: String, _reservation: Reservation) -> Result<String> {
    let _serial = SERIAL.acquire().await.map_err(|_| AppError::Clipboard("OCR unavailable".into()))?;
    if !cfg!(target_os = "windows") { return Err(AppError::Clipboard("Local OCR is currently available on Windows only".into())); }
    if !enabled(&app) { return Err(AppError::Clipboard("OCR disabled".into())); }
    let pool = app.state::<DatabaseState>().pool().await;
    let item = find_item_by_id(&pool, &id).await?.filter(|i| i.kind == ClipboardKind::Image && !i.is_sensitive)
        .ok_or_else(|| AppError::Clipboard("OCR supports non-sensitive saved images only".into()))?;
    if !source_allowed(&app, item.source_app_id.as_deref()) {
        return Err(AppError::Clipboard("OCR excluded source".into()));
    }
    if let Some(text) = item.search_text.as_ref().filter(|text| safe_text(text)) { return Ok(text.clone()); }
    if !item.size.is_some_and(|n| n > 0 && n <= MAX_BYTES as i64)
        || !matches!((item.width, item.height), (Some(w), Some(h)) if w > 0 && h > 0 && w <= 4096 && h <= 4096 && (w as u64)*(h as u64) <= MAX_PIXELS)
    {
        return Err(AppError::Clipboard("OCR image exceeds 12 MB / 12 megapixel limit".into()));
    }
    let hash = item.content.strip_suffix(".png").filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        .ok_or_else(|| AppError::Clipboard("Invalid image identity".into()))?.to_owned();
    let path = app.state::<ImageStore>().origin_path(&item.content);
    let text = tauri::async_runtime::spawn_blocking(move || {
        // Never send private data to a subprocess. Verify the app-owned image before decoding.
        let mut bytes = Vec::new();
        if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file() && m.len() <= MAX_BYTES as u64) {
            return Err(AppError::Clipboard("Saved image unavailable".into()));
        }
        std::fs::File::open(path).and_then(|f| f.take((MAX_BYTES+1) as u64).read_to_end(&mut bytes))
            .map_err(|_| AppError::Clipboard("Saved image unavailable".into()))?;
        if bytes.len() > MAX_BYTES || blake3::hash(&bytes).to_hex().as_str() != hash {
            return Err(AppError::Clipboard("Saved image changed".into()));
        }
        engine(&bytes)
    }).await.map_err(|_| AppError::Clipboard("OCR worker stopped".into()))??;
    if !source_allowed(&app, item.source_app_id.as_deref()) || !safe_text(&text) { return Err(AppError::Clipboard("OCR disabled, empty, oversized, or possibly sensitive".into())); }
    // Do not rewrite history timestamps. Predicate prevents updating a deleted/changed/sensitive row.
    if !save_image_ocr_text(&pool, &id, &item.content_hash, &text).await? {
        return Err(AppError::Clipboard("Image no longer eligible".into()));
    }
    // If disabled while SQL was in flight, remove only this job's result (never earlier history).
    if !source_allowed(&app, item.source_app_id.as_deref()) {
        let _ = sqlx::query("UPDATE clipboard_items SET search_text = NULL WHERE id = ? AND content_hash = ? AND search_text = ?")
            .bind(&id).bind(&item.content_hash).bind(&text).execute(&pool).await;
        return Err(AppError::Clipboard("OCR disabled".into()));
    }
    let _ = app.emit("clipboard://ocr-indexed", serde_json::json!({"id": id}));
    Ok(text)
}

#[cfg(not(target_os = "windows"))]
fn engine(_bytes: &[u8]) -> Result<String> {
    Err(AppError::Clipboard("Local OCR is currently available on Windows only".into()))
}

#[cfg(target_os = "windows")]
fn engine(bytes: &[u8]) -> Result<String> {
    use windows::Graphics::Imaging::{SoftwareBitmap, BitmapPixelFormat};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::DataWriter;
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
    let err = |_| AppError::Clipboard("Windows OCR unavailable or failed; install the desired Windows OCR language pack in Settings".into());
    unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.map_err(err)?;
    struct Runtime;
    impl Drop for Runtime { fn drop(&mut self) { unsafe { RoUninitialize() } } }
    let _runtime = Runtime;
    let engine = OcrEngine::TryCreateFromUserProfileLanguages().map_err(err)?;
    let dim = OcrEngine::MaxImageDimension().map_err(err)?.min(4096);
    let input = image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
    let (w, h) = input.into_dimensions().map_err(|_| AppError::Clipboard("Invalid PNG".into()))?;
    if w == 0 || h == 0 || w > dim || h > dim || u64::from(w)*u64::from(h) > MAX_PIXELS {
        return Err(AppError::Clipboard("Image exceeds native OCR size limit".into()));
    }
    let mut pixels = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
        .map_err(|_| AppError::Clipboard("Invalid PNG".into()))?.into_rgba8().into_raw();
    for pixel in pixels.chunks_exact_mut(4) { pixel.swap(0, 2); }
    let writer = DataWriter::new().map_err(err)?;
    writer.WriteBytes(&pixels).map_err(err)?;
    let buffer = writer.DetachBuffer().map_err(err)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(&buffer, BitmapPixelFormat::Bgra8, w as i32, h as i32).map_err(err)?;
    let operation = engine.RecognizeAsync(&bitmap).map_err(err)?;
    let deadline = std::time::Instant::now() + Duration::from_secs(20);
    while operation.Status().map_err(err)? == windows::Foundation::AsyncStatus::Started {
        if std::time::Instant::now() >= deadline {
            let _ = operation.Cancel();
            return Err(AppError::Clipboard("OCR timed out".into()));
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    let result = operation.get().map_err(err)?;
    let mut words = Vec::new();
    for line in result.Lines().map_err(err)? {
        for word in line.Words().map_err(err)? {
            if words.len() >= MAX_WORDS { return Err(AppError::Clipboard("OCR result is too large".into())); }
            let rect = word.BoundingRect().map_err(err)?;
            words.push(Word { text: word.Text().map_err(err)?.to_string(), x: rect.X, y: rect.Y, width: rect.Width, height: rect.Height });
        }
    }
    Ok(layout(words))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn word(text: &str, x: f32, y: f32) -> Word { Word {text:text.into(),x,y,width:20.0,height:12.0} }
    #[test]
    fn reconstruct_two_column_layout() {
        assert_eq!(layout(vec![word("Qty", 80.0, 0.0),word("2",80.0,22.0),word("Name",0.0,0.0),word("Box",0.0,22.0)]), "Name\tQty\nBox\t2");
    }
    #[test]
    fn words_in_same_cell_remain_words() {
        assert_eq!(layout(vec![word("Part",0.0,4.0),word("No",24.0,5.0)]), "Part No");
    }
    #[test]
    fn rejects_possible_credential_or_otp() {
        assert!(!safe_text("verification code: 123456"));
        assert!(!safe_text("123456"));
        assert!(safe_text("Name\tQty\nBox\t2"));
        assert!(!safe_text(&"x".repeat(MAX_TEXT + 1)));
    }
    #[test]
    fn queue_is_bounded_and_recovers_capacity() {
        let a = Reservation::new().unwrap();
        let b = Reservation::new().unwrap();
        let c = Reservation::new().unwrap();
        assert!(Reservation::new().is_err());
        drop(a);
        assert!(Reservation::new().is_ok());
        drop((b, c));
    }
}

//! Built-in background OCR and explicitly confirmed loopback OCR for selected images.
mod providers;
mod file_image;
mod cloud;
mod cloud_runtime;
pub(crate) mod paddle_plugin;
pub(crate) use cloud::{CloudProvider,CloudCredentials};
pub(crate) use cloud_runtime::{recognize as recognize_cloud,layout as cloud_layout};

use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use crate::clipboard::{contains_secret, ImageStore};
use crate::core::{AppError, Result};
use crate::db::{items::{find_item_by_id, replace_image_ocr_text, save_image_ocr_text}, models::ClipboardKind, DatabaseState};
use crate::settings::{OcrProvider, SettingsStore};

const MAX_BYTES: usize = 12 * 1024 * 1024;
const MAX_PIXELS: u64 = 12_000_000;
const MAX_TEXT: usize = 16 * 1024;
const MAX_WORDS: usize = 2_000;
const MAX_PENDING: usize = 3;
static PENDING: AtomicUsize = AtomicUsize::new(0);
static SERIAL: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(1);

#[derive(Clone)]
struct TokenBox { text: String, points: [[f32; 2];4] }

#[derive(Clone)]
struct Word {
    text: String,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
    tokens: Vec<TokenBox>,
}

const MAX_HTML: usize = 512 * 1024;

struct Recognition {
    text: String,
    width: u32,
    height: u32,
    words: Vec<Word>,
}

impl Recognition {
    fn cached(text: String) -> Self {
        Self { text, width: 0, height: 0, words: Vec::new() }
    }
}

pub(crate) struct LayoutExport {
    pub html: String,
    pub content_hash: String,
    pub file_digest: Option<String>,
    pub cloud_provider: Option<CloudProvider>,
}

fn valid_word(w: &Word) -> bool {
    !w.text.trim().is_empty()
        && [w.x, w.y, w.width, w.height].iter().all(|v| v.is_finite())
        && w.width > 0.0 && w.height > 0.0
}

fn escape_html(text: &str) -> String {
    let mut escaped = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => escaped.push_str("&amp;"),
            '<' => escaped.push_str("&lt;"),
            '>' => escaped.push_str("&gt;"),
            '"' => escaped.push_str("&quot;"),
            '\'' => escaped.push_str("&#39;"),
            // Avoid control characters in HTML documents.
            c if c.is_control() => escaped.push(' '),
            c => escaped.push(c),
        }
    }
    escaped
}

/// Self-contained original-pixel canvas with selectable OCR word boxes.
/// No remote resources, hyperlinks, executable content, or raw user CSS.
fn positioned_html(document: &Recognition) -> Result<String> {
    use std::fmt::Write as _;
    let (width, height) = (document.width, document.height);
    if width == 0 || height == 0 || width > 4096 || height > 4096
        || u64::from(width) * u64::from(height) > MAX_PIXELS || document.words.len() > MAX_WORDS
        || !safe_text(&document.text)
    {
        return Err(AppError::Clipboard("Invalid OCR layout".into()));
    }
    let mut rendered_text = String::new();
    for word in document.words.iter().filter(|word| valid_word(word)) {
        if rendered_text.len().saturating_add(word.text.len()).saturating_add(1) > MAX_TEXT {
            return Err(AppError::Clipboard("OCR layout text is too large".into()));
        }
        rendered_text.push_str(&word.text);
        rendered_text.push(' ');
    }
    if !safe_text(&rendered_text) {
        return Err(AppError::Clipboard("OCR layout text is possibly sensitive or invalid".into()));
    }
    let mut html = format!(r#"<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'unsafe-inline'"><title>OCR layout</title><style>html,body{{margin:0;background:white;color:black}}.page{{position:relative;overflow:hidden;background:white}}.word{{position:absolute;display:block;white-space:pre;overflow:hidden;line-height:1;font-family:Arial,sans-serif;box-sizing:border-box}}</style></head><body><main class="page" aria-label="Recognized text layout" style="width:{width}px;height:{height}px">"#);
    for w in &document.words {
        if !valid_word(w) { continue; }
        let left = w.x.floor().clamp(0.0, width as f32) as u32;
        let top = w.y.floor().clamp(0.0, height as f32) as u32;
        let right = (w.x + w.width).ceil().clamp(0.0, width as f32) as u32;
        let bottom = (w.y + w.height).ceil().clamp(0.0, height as f32) as u32;
        if right <= left || bottom <= top { continue; }
        let box_width = right - left;
        let box_height = bottom - top;
        let font = box_height.saturating_mul(8).div_ceil(10).max(1);
        // All interpolated CSS values are bounded integers. Text is escaped.
        let _ = write!(html, r#"<span class="word" style="left:{left}px;top:{top}px;width:{box_width}px;height:{box_height}px;font-size:{font}px">{}</span>"#, escape_html(&w.text));
        if html.len() > MAX_HTML {
            return Err(AppError::Clipboard("OCR layout is too large".into()));
        }
    }
    html.push_str("</main></body></html>");
    if html.len() > MAX_HTML { return Err(AppError::Clipboard("OCR layout is too large".into())); }
    Ok(html)
}
fn ordered_rows(words: &[Word]) -> Vec<Vec<&Word>> {
    let mut words: Vec<&Word> = words.iter().filter(|w| valid_word(w)).collect();
    words.sort_by(|a, b| (a.y + a.height / 2.0).total_cmp(&(b.y + b.height / 2.0)));
    let mut rows: Vec<Vec<&Word>> = Vec::new();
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
    for row in &mut rows { row.sort_by(|a, b| a.x.total_cmp(&b.x)); }
    rows
}

fn layout(words: &[Word]) -> String {
    ordered_rows(words).into_iter().map(|row| {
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

pub(crate) fn safe_text(text: &str) -> bool {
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
    app.try_state::<SettingsStore>().is_some_and(|store| store.with_current(|settings| {
        let capture = &settings.clipboard.capture;
        Ok(capture.image && capture.image_ocr)
    }).unwrap_or(false))
}

fn source_allowed(app: &AppHandle, source: Option<&str>) -> bool {
    app.try_state::<SettingsStore>().is_some_and(|store| store.with_current(|settings| {
        let clipboard = &settings.clipboard;
        Ok(clipboard.capture.image && clipboard.capture.image_ocr
            && !source.is_some_and(|source| clipboard.filters.excluded_app_ids.iter().any(|id| id == source)))
    }).unwrap_or(false))
}

/// Only called for newly inserted image records. Full queue drops requests instead of blocking capture.
pub fn enqueue(app: &AppHandle, id: String) {
    if !cfg!(target_os = "windows") || !enabled(app) ||
        !app.state::<SettingsStore>().with_current(|s| Ok(s.clipboard.capture.ocr_plugins.enabled(OcrProvider::Native))).unwrap_or(false) { return; }
    let Ok(reservation) = Reservation::new() else { return; };
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        // Give capture/UI a head start. The bounded queue is single flight.
        tokio::time::sleep(Duration::from_millis(350)).await;
        let _ = run(app, id, reservation, false, false, false, false, None).await;
    });
}

/// Explicit retry/read from clipboard window only; never accepts paths or arbitrary commands.
pub async fn recognize(app: AppHandle, id: String, regenerate: bool, requested: Option<OcrProvider>) -> Result<String> {
    let reservation = Reservation::new()?;
    if let Some(item) = file_image::candidate(&app, &id).await? {
        if requested.is_some_and(|provider| provider != OcrProvider::Native) {
            return Err(AppError::Clipboard("File-image OCR supports the native provider only".into()));
        }
        let _reservation = reservation;
        return Ok(file_image::run(app, item).await?.0.text);
    }
    Ok(run(app, id, reservation, false, true, regenerate, false, requested).await?.0.text)
}

/// Re-recognize only after the user requests geometry. Cached searchable text stays intact.
pub(crate) async fn recognize_layout(app: AppHandle, id: String, requested: Option<OcrProvider>) -> Result<LayoutExport> {
    let reservation = Reservation::new()?;
    if let Some(item) = file_image::candidate(&app, &id).await? {
        if requested.is_some_and(|provider| provider != OcrProvider::Native) {
            return Err(AppError::Clipboard("File-image OCR supports the native provider only".into()));
        }
        let _reservation = reservation;
        let content_hash = item.content_hash.clone();
        let (document, digest) = file_image::run(app, item).await?;
        return Ok(LayoutExport { html: positioned_html(&document)?, content_hash, file_digest: Some(digest), cloud_provider: None });
    }
    let (document, content_hash) = run(app, id, reservation, true, true, false, false, requested).await?;
    Ok(LayoutExport { html: positioned_html(&document)?, content_hash, file_digest: None, cloud_provider: None })
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageSelectionSpan {
    text: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    separator: &'static str,
    grapheme_count: usize,
    #[serde(skip)]
    token_geometry: bool,
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageSelectionPayload {
    session_id: String,
    image_path: String,
    id: String,
    content_hash: String,
    width: u32,
    height: u32,
    precision: &'static str,
    spans: Vec<ImageSelectionSpan>,
}

// AABB selection is supported for horizontal left-to-right token quads only.
fn horizontal_tokens(word: &Word, width: u32, height: u32) -> Option<Vec<(&str, paste3000_core::image_text::PixelRect)>> {
    use paste3000_core::image_text::{grapheme_count, PixelRect};
    if word.tokens.is_empty() || word.text.chars().any(|c| matches!(c as u32, 0x0590..=0x08ff | 0xfb1d..=0xfdff | 0xfe70..=0xfeff | 0x10800..=0x10fff | 0x1e800..=0x1eeff)) {
        return None;
    }
    if word.tokens.iter().map(|t| grapheme_count(&t.text)).sum::<usize>() != grapheme_count(&word.text) { return None; }
    let mut result = Vec::with_capacity(word.tokens.len());
    let mut right = 0.0f64;
    for t in &word.tokens {
        let [a,b,c,d] = t.points;
        let height_est = (c[1]-b[1]).min(d[1]-a[1]);
        if height_est <= 0.0 || b[0] <= a[0] || c[0] <= d[0]
            || (b[1]-a[1]).abs().max((c[1]-d[1]).abs()) > height_est*0.20
            || (d[0]-a[0]).abs().max((c[0]-b[0]).abs()) > height_est*0.20 {
            return None;
        }
        let (mut x,mut y,mut end_x,mut end_y) = (f32::INFINITY,f32::INFINITY,f32::NEG_INFINITY,f32::NEG_INFINITY);
        for [px,py] in t.points { x=x.min(px); y=y.min(py); end_x=end_x.max(px); end_y=end_y.max(py); }
        let rect=PixelRect::new(x.into(),y.into(),(end_x-x).into(),(end_y-y).into(),width.into(),height.into())?;
        if rect.x() + 0.5 < right { return None; }
        right=rect.x()+rect.width();
        result.push((t.text.as_str(),rect));
    }
    Some(result)
}

fn image_selection_spans(document: &Recognition) -> Result<Vec<ImageSelectionSpan>> {
    use paste3000_core::image_text::PixelRect;
    let (width, height) = (document.width, document.height);
    let invalid = || AppError::Clipboard("Invalid OCR image geometry".into());
    if width == 0 || height == 0 || width > 4096 || height > 4096
        || u64::from(width) * u64::from(height) > MAX_PIXELS || document.words.len() > MAX_WORDS
        || !safe_text(&document.text) { return Err(invalid()); }
    let mut spans = Vec::new();
    let mut joined = String::new();
    let mut remaining_extra = MAX_WORDS.saturating_sub(document.words.len());
    for row in ordered_rows(&document.words) {
        for (i, word) in row.iter().enumerate() {
            let separator = if spans.is_empty() { "" } else if i == 0 { "\n" }
                else if word.x - row[i-1].x - row[i-1].width > 1.2 * word.height.max(row[i-1].height) { "\t" } else { " " };
            let rect = PixelRect::new(word.x.into(), word.y.into(), word.width.into(), word.height.into(), width.into(), height.into()).ok_or_else(invalid)?;
            let text = word.text.replace(['\t', '\r', '\n'], " ");
            if joined.len().saturating_add(text.len()).saturating_add(separator.len()) > MAX_TEXT { return Err(invalid()); }
            joined.push_str(separator);
            joined.push_str(&text);
            if let Some(tokens) = horizontal_tokens(word,width,height)
                .filter(|tokens| tokens.len().saturating_sub(1) <= remaining_extra) {
                remaining_extra -= tokens.len().saturating_sub(1);
                for (i, (text, rect)) in tokens.into_iter().enumerate() {
                    spans.push(ImageSelectionSpan { text: text.to_owned(), x: rect.x(), y: rect.y(), width: rect.width(), height: rect.height(), separator: if i == 0 { separator } else { "" }, grapheme_count: 0, token_geometry: true });
                }
            } else {
                spans.push(ImageSelectionSpan { text, x: rect.x(), y: rect.y(), width: rect.width(), height: rect.height(), separator, grapheme_count: 0, token_geometry: false });
            }
        }
    }
    if !safe_text(&joined) { return Err(invalid()); }
    Ok(spans)
}

type SelectionModel = paste3000_core::image_text::ImageTextDocument;
struct SelectionSession {
    session_id: String,
    id: String,
    content_hash: String,
    provider: OcrProvider,
    model: SelectionModel,
    created: std::time::Instant,
}
static IMAGE_SELECTION: std::sync::Mutex<Option<SelectionSession>> = std::sync::Mutex::new(None);
fn selection_unavailable() -> AppError { AppError::Clipboard("Image text selection expired or unavailable".into()) }
fn selection_model(spans: &[ImageSelectionSpan], width: u32, height: u32, provider: OcrProvider) -> Result<SelectionModel> {
    use paste3000_core::image_text::{GeometryPrecision, PixelRect, SpanSeparator, TextSpan};
    let entries = spans.iter().map(|span| {
        let precision = if span.token_geometry { GeometryPrecision::TokenEstimate } else if provider == OcrProvider::PaddleV6 { GeometryPrecision::Line } else { GeometryPrecision::Word };
        let separator = match span.separator { " " => SpanSeparator::Space, "\t" => SpanSeparator::Tab, "\n" => SpanSeparator::Newline, _ => SpanSeparator::None };
        let rect = PixelRect::new(span.x, span.y, span.width, span.height, width.into(), height.into()).ok_or_else(selection_unavailable)?;
        let span = TextSpan::new(&span.text, rect, precision, None).ok_or_else(selection_unavailable)?;
        Ok((separator, span))
    }).collect::<Result<Vec<_>>>()?;
    SelectionModel::new(entries).ok_or_else(selection_unavailable)
}

pub(crate) fn close_image_selection(session_id: &str) {
    if let Ok(mut current) = IMAGE_SELECTION.lock() {
        if current.as_ref().is_some_and(|s| s.session_id == session_id) { *current = None; }
    }
}

pub(crate) async fn select_image_text(app: &AppHandle, session_id: &str, start: paste3000_core::image_text::TextAnchor, end: paste3000_core::image_text::TextAnchor) -> Result<paste3000_core::image_text::TextSelection> {
    let (id, hash, provider, selection) = {
        let mut current = IMAGE_SELECTION.lock().map_err(|_| selection_unavailable())?;
        if current.as_ref().is_some_and(|s| s.created.elapsed() > Duration::from_secs(300)) { *current = None; }
        let s = current.as_ref().filter(|s| s.session_id == session_id).ok_or_else(selection_unavailable)?;
        (s.id.clone(), s.content_hash.clone(), s.provider, s.model.select(start, end).ok_or_else(selection_unavailable)?)
    };
    validate_layout_source(app, &id, &hash).await?;
    if !app.state::<SettingsStore>().with_current(|s| Ok(s.clipboard.capture.ocr_plugins.enabled(provider)))? {
        close_image_selection(session_id);
        return Err(selection_unavailable());
    }
    if !IMAGE_SELECTION.lock().map_err(|_| selection_unavailable())?.as_ref().is_some_and(|s| s.session_id == session_id) {
        return Err(selection_unavailable());
    }
    Ok(selection)
}

/// Explicit, source-bound geometry. This IPC permits only verified in-process /
/// installed local engines; even configured loopback OCR is excluded here.
pub(crate) async fn recognize_image_selection(app: AppHandle, id: String, content_hash: String, provider: OcrProvider) -> Result<ImageSelectionPayload> {
    if !matches!(provider, OcrProvider::Native | OcrProvider::PaddleV6) {
        return Err(AppError::Clipboard("Image selection requires an installed local OCR engine".into()));
    }
    validate_layout_source(&app, &id, &content_hash).await?;
    *IMAGE_SELECTION.lock().map_err(|_| selection_unavailable())? = None;
    let reservation = Reservation::new()?;
    let (document, actual_hash) = run(app.clone(), id.clone(), reservation, true, true, false, true, Some(provider)).await?;
    if actual_hash != content_hash { return Err(AppError::Clipboard("OCR image changed".into())); }
    validate_layout_source(&app, &id, &content_hash).await?;
    let mut spans = image_selection_spans(&document)?;
    let precision = if provider != OcrProvider::PaddleV6 { "word" }
        else if spans.iter().all(|s| s.token_geometry) { "token" }
        else if spans.iter().any(|s| s.token_geometry) { "mixed" }
        else { "line" };
    let pool = app.state::<DatabaseState>().pool().await;
    let item = find_item_by_id(&pool, &id).await?
        .filter(|item| item.kind == ClipboardKind::Image && !item.is_sensitive && item.content_hash == content_hash)
        .ok_or_else(|| AppError::Clipboard("OCR image no longer eligible".into()))?;
    if item.width != Some(i64::from(document.width)) || item.height != Some(i64::from(document.height)) {
        return Err(AppError::Clipboard("OCR source dimensions changed".into()));
    }
    let image_path = app.state::<ImageStore>().origin_path(&item.content).to_string_lossy().into_owned();
    let session_id = uuid::Uuid::new_v4().to_string();
    let model = selection_model(&spans, document.width, document.height, provider)?;
    for (index, span) in spans.iter_mut().enumerate() {
        span.grapheme_count = model.span_grapheme_count(index).ok_or_else(selection_unavailable)?;
    }
    let session = SelectionSession { session_id: session_id.clone(), id: id.clone(), content_hash: content_hash.clone(), provider, model, created: std::time::Instant::now() };
    *IMAGE_SELECTION.lock().map_err(|_| selection_unavailable())? = Some(session);
    Ok(ImageSelectionPayload { session_id, image_path, id, content_hash, width: document.width, height: document.height, precision, spans })
}

/// Re-check the exact selected source after the native save dialog.
pub(crate) async fn validate_export_source(app: &AppHandle, id: &str, layout: &LayoutExport) -> Result<()> {
    if let Some(provider) = layout.cloud_provider {
        cloud_runtime::validate(app, id, &layout.content_hash, provider).await
    } else if let Some(digest) = &layout.file_digest {
        file_image::validate_digest(app, id, &layout.content_hash, digest).await
    } else {
        validate_layout_source(app, id, &layout.content_hash).await
    }
}

/// Re-check after a dialog delay before exposing the result or writing a file.
pub(crate) async fn validate_layout_source(app: &AppHandle, id: &str, hash: &str) -> Result<()> {
    let pool = app.state::<DatabaseState>().pool().await;
    let item = find_item_by_id(&pool, id).await?
        .filter(|item| item.kind == ClipboardKind::Image && !item.is_sensitive && item.content_hash == hash)
        .ok_or_else(|| AppError::Clipboard("OCR image no longer eligible".into()))?;
    if !source_allowed(app, item.source_app_id.as_deref()) {
        return Err(AppError::Clipboard("OCR disabled or excluded source".into()));
    }
    Ok(())
}

fn active_provider(configured: OcrProvider, manual: bool) -> OcrProvider {
    if manual { configured } else { OcrProvider::Native }
}

async fn run(app: AppHandle, id: String, _reservation: Reservation, with_layout: bool, manual: bool, regenerate: bool, capture_tokens: bool, requested: Option<OcrProvider>) -> Result<(Recognition, String)> {
    // Read only scalar settings; do not clone the full profile on every image.
    let (provider, port, language) = app.state::<SettingsStore>().with_current(|settings| {
        let capture = &settings.clipboard.capture;
        let provider = active_provider(requested.unwrap_or(capture.ocr_provider), manual);
        if !capture.ocr_plugins.enabled(provider) {
            return Err(AppError::Clipboard("OCR plugin is disabled or uninstalled".into()));
        }
        let port = if manual && requested.is_some_and(|p| p != capture.ocr_provider) { 0 } else { capture.ocr_port };
        Ok((provider, port, settings.appearance.language))
    })?;
    if provider == OcrProvider::Native && !cfg!(target_os = "windows") {
        return Err(AppError::Clipboard("Built-in OCR is available on Windows only. Choose a local provider in Settings.".into()));
    }
    let _native_serial = if provider == OcrProvider::Native {
        Some(SERIAL.acquire().await.map_err(|_| AppError::Clipboard("OCR unavailable".into()))?)
    } else { None };
    if !enabled(&app) || !app.state::<SettingsStore>().with_current(|s| Ok(s.clipboard.capture.ocr_plugins.enabled(provider)))? { return Err(AppError::Clipboard("OCR disabled".into())); }
    let pool = app.state::<DatabaseState>().pool().await;
    let item = find_item_by_id(&pool, &id).await?.filter(|i| i.kind == ClipboardKind::Image && !i.is_sensitive)
        .ok_or_else(|| AppError::Clipboard("OCR supports non-sensitive saved images only".into()))?;
    if !source_allowed(&app, item.source_app_id.as_deref()) {
        return Err(AppError::Clipboard("OCR excluded source".into()));
    }
    if let Some(text) = item.search_text.as_ref().filter(|_| !regenerate) {
        if !safe_text(text) {
            return Err(AppError::Clipboard("OCR stored result is possibly sensitive or invalid".into()));
        }
        if !with_layout && provider == OcrProvider::Native {
            return Ok((Recognition::cached(text.clone()), item.content_hash));
        }
    }
    if !item.size.is_some_and(|n| n > 0 && n <= MAX_BYTES as i64)
        || !matches!((item.width, item.height), (Some(w), Some(h)) if w > 0 && h > 0 && w <= 4096 && h <= 4096 && (w as u64)*(h as u64) <= MAX_PIXELS)
    {
        return Err(AppError::Clipboard("OCR image exceeds 12 MB / 12 megapixel limit".into()));
    }
    let hash = item.content.strip_suffix(".png").filter(|h| h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()))
        .ok_or_else(|| AppError::Clipboard("Invalid image identity".into()))?.to_owned();
    if provider.loopback() {
        use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
        let endpoint = providers::endpoint(provider, port)?;
        let message = if language == crate::settings::Language::ZhCN {
            format!("将当前选中图片发送到 {endpoint} 进行 OCR？只信任自己部署的服务；服务可能保留图片。")
        } else {
            format!("Send this selected image to {endpoint} for OCR? Only use a service you trust; it may retain the image.")
        };
        let dialog_app = app.clone();
        let confirmed = tauri::async_runtime::spawn_blocking(move || dialog_app.dialog().message(message)
            .buttons(MessageDialogButtons::OkCancel).blocking_show())
            .await.map_err(|_| AppError::Clipboard("OCR confirmation failed".into()))?;
        if !confirmed { return Err(AppError::Clipboard("OCR cancelled".into())); }
    }
    let _manual_serial = if provider != OcrProvider::Native {
        Some(SERIAL.acquire().await.map_err(|_| AppError::Clipboard("OCR unavailable".into()))?)
    } else { None };
    let still_selected = || {
        app.state::<SettingsStore>().with_current(|settings| {
            let current = &settings.clipboard.capture;
            let selected = active_provider(requested.unwrap_or(current.ocr_provider), manual);
            let selected_port = if manual && requested.is_some_and(|p| p != current.ocr_provider) { 0 } else { current.ocr_port };
            Ok(current.image && current.image_ocr && current.ocr_plugins.enabled(provider)
                && selected == provider && (!provider.loopback() || selected_port == port))
        }).unwrap_or(false)
    };
    if !still_selected() { return Err(AppError::Clipboard("OCR provider changed; retry.".into())); }
    let path = app.state::<ImageStore>().origin_path(&item.content);
    let document = if provider == OcrProvider::Native {
        // Preserve the native path's one blocking worker, with no HTTP client or extra preflight.
        tauri::async_runtime::spawn_blocking(move || engine(&verified_bytes(&path, &hash)?))
            .await.map_err(|_| AppError::Clipboard("OCR worker stopped".into()))??
    } else if provider == OcrProvider::PaddleV6 {
        validate_layout_source(&app, &id, &item.content_hash).await?;
        if !still_selected() { return Err(AppError::Clipboard("OCR provider changed; retry.".into())); }
        let worker_app = app.clone();
        tauri::async_runtime::spawn_blocking(move ||
            paddle_plugin::recognize(&worker_app, paddle_plugin::PaddlePreset::Small, verified_bytes(&path, &hash)?, capture_tokens))
            .await.map_err(|_| AppError::Clipboard("OCR worker stopped".into()))??
    } else {
        validate_layout_source(&app, &id, &item.content_hash).await?;
        let prepared = tauri::async_runtime::spawn_blocking(move ||
            providers::prepare(provider, port, verified_bytes(&path, &hash)?))
            .await.map_err(|_| AppError::Clipboard("OCR worker stopped".into()))??;
        // Large PNG/base64/JSON preparation has completed; re-check consent scope
        // immediately before the network request. The background path never calls send().
        validate_layout_source(&app, &id, &item.content_hash).await?;
        if !still_selected() { return Err(AppError::Clipboard("OCR provider changed; retry.".into())); }
        providers::send(prepared).await?
    };
    if !still_selected() { return Err(AppError::Clipboard("OCR provider changed; retry.".into())); }
    if !safe_text(&document.text) {
        return Err(AppError::Clipboard("OCR empty, oversized, or possibly sensitive".into()));
    }
    validate_layout_source(&app, &id, &item.content_hash).await?;
    let already_indexed = if provider == OcrProvider::Native {
        item.search_text.is_some()
    } else {
        // The background worker may have finished while the confirmation was open.
        find_item_by_id(&pool, &id).await?
            .filter(|i| i.kind == ClipboardKind::Image && !i.is_sensitive && i.content_hash == item.content_hash)
            .ok_or_else(|| AppError::Clipboard("OCR image no longer eligible".into()))?
            .search_text.is_some()
    };
    if already_indexed && !regenerate {
        // Geometry and manual providers may re-recognize, but never overwrite a cached text index.
        return Ok((document, item.content_hash));
    }
    let text = &document.text;
    // Do not rewrite history timestamps. Predicate prevents updating a deleted/changed/sensitive row.
    let previous = item.search_text.as_deref();
    let updated = if regenerate {
        replace_image_ocr_text(&pool, &id, &item.content_hash, previous, Some(text)).await?
    } else {
        save_image_ocr_text(&pool, &id, &item.content_hash, text).await?
    };
    if !updated {
        return Err(AppError::Clipboard("Image no longer eligible".into()));
    }
    // If disabled while SQL was in flight, remove only this job's result (never earlier history).
    if !source_allowed(&app, item.source_app_id.as_deref()) || !still_selected() {
        let previous = if regenerate { previous } else { None };
        let _ = replace_image_ocr_text(&pool, &id, &item.content_hash, Some(text), previous).await;
        return Err(AppError::Clipboard("OCR disabled".into()));
    }
    let _ = app.emit("clipboard://ocr-indexed", serde_json::json!({"id": id}));
    Ok((document, item.content_hash))
}

/// Verify the app-owned image before decoding or manual loopback transfer.
fn verified_bytes(path: &std::path::Path, hash: &str) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_file() && m.len() <= MAX_BYTES as u64) {
        return Err(AppError::Clipboard("Saved image unavailable".into()));
    }
    std::fs::File::open(path).and_then(|f| f.take((MAX_BYTES+1) as u64).read_to_end(&mut bytes))
        .map_err(|_| AppError::Clipboard("Saved image unavailable".into()))?;
    if bytes.len() > MAX_BYTES || blake3::hash(&bytes).to_hex().as_str() != hash {
        return Err(AppError::Clipboard("Saved image changed".into()));
    }
    Ok(bytes)
}

fn engine(bytes: &[u8]) -> Result<Recognition> {
    engine_format(bytes, image::ImageFormat::Png)
}

#[cfg(not(target_os = "windows"))]
fn engine_format(_bytes: &[u8], _format: image::ImageFormat) -> Result<Recognition> {
    Err(AppError::Clipboard("Local OCR is currently available on Windows only".into()))
}

#[cfg(target_os = "windows")]
fn engine_format(bytes: &[u8], format: image::ImageFormat) -> Result<Recognition> {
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
    let input = image::ImageReader::with_format(std::io::Cursor::new(bytes), format);
    let (w, h) = input.into_dimensions().map_err(|_| AppError::Clipboard("Invalid or unsupported OCR image".into()))?;
    if w == 0 || h == 0 || w > dim || h > dim || u64::from(w)*u64::from(h) > MAX_PIXELS {
        return Err(AppError::Clipboard("Image exceeds native OCR size limit".into()));
    }
    let mut pixels = image::load_from_memory_with_format(bytes, format)
        .map_err(|_| AppError::Clipboard("Invalid or unsupported OCR image".into()))?.into_rgba8().into_raw();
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
            words.push(Word { text: word.Text().map_err(err)?.to_string(), x: rect.X, y: rect.Y, width: rect.Width, height: rect.Height, tokens: Vec::new() });
        }
    }
    let text = layout(&words);
    Ok(Recognition { text, width: w, height: h, words })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn word(text: &str, x: f32, y: f32) -> Word { Word {text:text.into(),x,y,width:20.0,height:12.0,tokens:Vec::new()} }
    #[test]
    fn token_geometry_preserves_unequal_widths_and_falls_back_for_rotation() {
        let mut first = word("ABC",0.,0.);
        first.tokens=vec![
            TokenBox{text:"A".into(),points:[[0.,0.],[3.,0.],[3.,12.],[0.,12.]]},
            TokenBox{text:"BC".into(),points:[[3.,0.],[20.,0.],[20.,12.],[3.,12.]]},
        ];
        let mut doc=Recognition{text:"ABC".into(),width:100,height:100,words:vec![first]};
        let spans=image_selection_spans(&doc).unwrap();
        assert_eq!(spans.len(),2);
        assert_eq!(spans[0].width,3.);
        assert_eq!(spans[1].width,17.);
        assert_eq!(spans[1].separator,"");
        let model=selection_model(&spans,100,100,OcrProvider::PaddleV6).unwrap();
        use paste3000_core::image_text::TextAnchor;
        let sel=model.select(TextAnchor{span:0,boundary:1},TextAnchor{span:1,boundary:2}).unwrap();
        assert_eq!(sel.text,"BC");
        doc.words[0].tokens[1].points=[[3.,0.],[20.,8.],[20.,20.],[3.,12.]];
        let spans=image_selection_spans(&doc).unwrap();
        assert_eq!(spans.len(),1);
        assert!(!spans[0].token_geometry);
    }
    #[test]
    fn image_selection_preserves_reading_order_and_separators() {
        let document = Recognition { text: "Name Qty Box 2".into(), width: 200, height: 100,
            words: vec![word("Qty", 80.0, 0.0), word("2", 80.0, 22.0), word("Name", 0.0, 0.0), word("Box", 0.0, 22.0)] };
        let spans = image_selection_spans(&document).unwrap();
        assert_eq!(spans.iter().map(|s| format!("{}{}", s.separator, s.text)).collect::<String>(), "Name\tQty\nBox\t2");
        assert_eq!((spans[1].x, spans[1].width), (80.0, 20.0));
    }

    #[test]
    fn image_selection_rejects_invalid_or_sensitive_geometry() {
        let mut document = Recognition { text: "Sample".into(), width: 100, height: 100, words: vec![word("Sample", 90.0, 0.0)] };
        assert!(image_selection_spans(&document).is_err());
        document.words = vec![word("password", 0.0, 0.0)];
        assert!(image_selection_spans(&document).is_err());
        document.words = vec![];
        assert!(image_selection_spans(&document).is_err());
    }

    #[test]
    fn optional_provider_never_routes_background_ocr() {
        for provider in [OcrProvider::Native, OcrProvider::PaddleX, OcrProvider::UmiOcr, OcrProvider::PaddleV6] {
            assert_eq!(active_provider(provider, false), OcrProvider::Native);
            assert_eq!(active_provider(provider, true), provider);
        }
    }
    #[test]
    fn reconstruct_two_column_layout() {
        assert_eq!(layout(&[word("Qty", 80.0, 0.0),word("2",80.0,22.0),word("Name",0.0,0.0),word("Box",0.0,22.0)]), "Name\tQty\nBox\t2");
    }
    #[test]
    fn words_in_same_cell_remain_words() {
        assert_eq!(layout(&[word("Part",0.0,4.0),word("No",24.0,5.0)]), "Part No");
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
    #[test]
    fn positioned_html_retains_original_relative_geometry_and_escapes_text() {
        let doc = Recognition {
            text: "Invoice & Qty".into(), width: 480, height: 160,
            words: vec![word("Invoice & '<tag>'", 20.0, 15.0), word("Qty", 310.0, 15.0),
                        word("2", 310.0, 80.0), word("<img src=x onerror=alert(1)>", 20.0, 80.0)],
        };
        let html = positioned_html(&doc).unwrap();
        assert!(html.contains("width:480px;height:160px"));
        assert!(html.contains("left:20px;top:15px;width:20px;height:12px"));
        assert!(html.contains("left:310px;top:80px;width:20px;height:12px"));
        assert!(html.contains("Invoice &amp; &#39;&lt;tag&gt;&#39;"));
        assert!(html.contains("&lt;img src=x onerror=alert(1)&gt;"));
        assert!(!html.contains("<img"));
        assert!(!html.contains("<script"));
        assert!(!html.contains("url("));
        assert!(html.contains("default-src 'none'"));
    }

    #[test]
    fn positioned_html_clips_out_of_page_boxes_and_rejects_invalid_dimensions() {
        let mut doc = Recognition {
            text: "Box".into(), width: 100, height: 100,
            words: vec![word("outside", 110.0, 20.0), word("Box", 90.0, 95.0)],
        };
        let html = positioned_html(&doc).unwrap();
        assert!(!html.contains(">outside<"));
        assert!(html.contains("left:90px;top:95px;width:10px;height:5px"));
        doc.width = 0;
        assert!(positioned_html(&doc).is_err());
    }
    #[test]
    fn positioned_html_rejects_sensitive_words_even_if_summary_is_benign() {
        let document = Recognition {
            text: "Invoice".into(), width: 100, height: 100,
            words: vec![word("password", 0.0, 0.0), word("example", 0.0, 20.0)],
        };
        assert!(positioned_html(&document).is_err());
    }
}

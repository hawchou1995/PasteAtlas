use tauri::{AppHandle, Manager, WebviewWindow};
use crate::core::{AppError, Result};

// A second manual OCR command never opens a competing native confirmation/file dialog.
// Background indexing uses its own OCR queue and does not acquire this lock.
static MANUAL_OCR: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn begin_manual_ocr() -> Result<(tokio::sync::MutexGuard<'static, ()>, crate::window::ClipboardDialogLease)> {
    let guard = MANUAL_OCR.try_lock().map_err(|_| AppError::Clipboard("Another manual OCR operation is active".into()))?;
    Ok((guard, crate::window::keep_clipboard_visible_for_dialog()))
}


#[tauri::command]
pub async fn recognize_clipboard_image(app: AppHandle, window: WebviewWindow, id: String, regenerate: Option<bool>, provider: Option<crate::settings::OcrProvider>) -> Result<String> {
    if window.label() != crate::window::CLIPBOARD_WINDOW_LABEL {
        return Err(AppError::Clipboard("Clipboard window required".into()));
    }
    let _manual = begin_manual_ocr()?;
    crate::ocr::recognize(app, id, regenerate.unwrap_or(false), provider).await
}

#[tauri::command]
pub async fn recognize_image_selection(app: AppHandle, window: WebviewWindow, id: String, content_hash: String, provider: crate::settings::OcrProvider) -> Result<crate::ocr::ImageSelectionPayload> {
    if window.label() != crate::window::CLIPBOARD_WINDOW_LABEL {
        return Err(AppError::Clipboard("Clipboard window required".into()));
    }
    let _manual = begin_manual_ocr()?;
    crate::ocr::recognize_image_selection(app, id, content_hash, provider).await
}

#[tauri::command]
pub async fn select_image_text(app: AppHandle, window: WebviewWindow, session_id: String, start: paste3000_core::image_text::TextAnchor, end: paste3000_core::image_text::TextAnchor, copy: bool, guard: tauri::State<'_, std::sync::Arc<crate::clipboard::WritebackGuard>>) -> Result<paste3000_core::image_text::TextSelection> {
    if window.label() != crate::window::CLIPBOARD_WINDOW_LABEL || !window.is_visible().unwrap_or(false) {
        return Err(AppError::Clipboard("Visible clipboard window required".into()));
    }
    let selection = crate::ocr::select_image_text(&app, &session_id, start, end).await?;
    if copy {
        if !window.is_visible().unwrap_or(false) { return Err(AppError::Clipboard("Visible clipboard window required".into())); }
        super::ai::copy_ai_result(window, guard, selection.text.clone())?;
    }
    Ok(selection)
}

#[tauri::command]
pub fn close_image_selection(window: WebviewWindow, session_id: String) -> Result<()> {
    if window.label() != crate::window::CLIPBOARD_WINDOW_LABEL {
        return Err(AppError::Clipboard("Clipboard window required".into()));
    }
    crate::ocr::close_image_selection(&session_id);
    Ok(())
}

/// Save the selected image's local OCR text geometry to a self-contained HTML file.
/// The destination must be chosen through the native dialog; never accept a caller path.
#[tauri::command]
pub async fn save_ocr_layout(app: AppHandle, window: WebviewWindow, id: String, provider: Option<crate::settings::OcrProvider>, cloud_provider: Option<crate::ocr::CloudProvider>) -> Result<bool> {
    use std::io::Write;
    use tauri_plugin_dialog::DialogExt;
    if window.label() != crate::window::CLIPBOARD_WINDOW_LABEL {
        return Err(AppError::Clipboard("Clipboard window required".into()));
    }
    let _manual = begin_manual_ocr()?;
    let layout = if let Some(cloud) = cloud_provider {
        crate::ocr::cloud_layout(&app, &id, cloud).await?
    } else {
        crate::ocr::recognize_layout(app.clone(), id.clone(), provider).await?
    };
    let Some(target) = app.dialog().file()
        .add_filter("HTML", &["html"])
        .set_file_name("ocr-layout.html")
        .blocking_save_file() else {
        return Ok(false);
    };
    let path = target.into_path().map_err(|_| AppError::Clipboard("Invalid save path".into()))?;
    if !path.extension().and_then(|ext| ext.to_str()).is_some_and(|ext| ext.eq_ignore_ascii_case("html")) {
        return Err(AppError::Clipboard("Choose an .html destination".into()));
    }
    crate::ocr::validate_export_source(&app, &id, &layout).await?;
    tauri::async_runtime::spawn_blocking(move || {
        let parent = path.parent().ok_or_else(|| AppError::Clipboard("Invalid save directory".into()))?;
        let failure = |_| AppError::Clipboard("Could not save OCR layout; choose a new filename".into());
        let mut file = tempfile::NamedTempFile::new_in(parent).map_err(failure)?;
        file.write_all(layout.html.as_bytes()).map_err(failure)?;
        file.persist_noclobber(&path)
            .map_err(|_| AppError::Clipboard("Could not save OCR layout; choose a new filename".into()))?;
        Ok(true)
    }).await.map_err(|_| AppError::Clipboard("OCR export worker stopped".into()))?
}


/// The only cloud OCR IPC entry: user-selected clipboard window, one request.
#[tauri::command]
pub async fn recognize_cloud_ocr(app: AppHandle, window: WebviewWindow, id: String, provider: crate::ocr::CloudProvider, credentials: crate::ocr::CloudCredentials) -> Result<String> {
    if window.label() != crate::window::CLIPBOARD_WINDOW_LABEL {
        return Err(AppError::Clipboard("Clipboard window required".into()));
    }
    let _manual = begin_manual_ocr()?;
    crate::ocr::recognize_cloud(app,id,provider,credentials).await
}
/// Optional official local model registration is managed by Preferences only.
fn require_preference(window: &WebviewWindow) -> Result<()> {
    if window.label() != crate::window::PREFERENCE_WINDOW_LABEL {
        return Err(AppError::Clipboard("Preference window required".into()));
    }
    Ok(())
}

#[tauri::command]
pub async fn get_paddle_ocr_status(app: AppHandle, window: WebviewWindow) -> Result<crate::ocr::paddle_plugin::PaddleStatus> {
    require_preference(&window)?;
    crate::ocr::paddle_plugin::status(&app).await
}

#[tauri::command]
pub async fn install_paddle_ocr_pack(app: AppHandle, window: WebviewWindow) -> Result<bool> {
    require_preference(&window)?;
    if crate::ocr::paddle_plugin::install(app.clone()).await?.is_none() {
        return Ok(false);
    }
    let next = app.state::<crate::settings::SettingsStore>().update(serde_json::json!({
        "clipboard": {"capture": {"ocrPlugins": {"paddleV6": "enabled"}}}
    }))?;
    super::settings::emit_settings_updated(&app, &next);
    Ok(true)
}

#[tauri::command]
pub async fn uninstall_paddle_ocr_pack(app: AppHandle, window: WebviewWindow, preset: crate::ocr::paddle_plugin::PaddlePreset) -> Result<bool> {
    require_preference(&window)?;
    let removed = crate::ocr::paddle_plugin::uninstall(app.clone(), preset).await?;
    if preset == crate::ocr::paddle_plugin::PaddlePreset::Small {
        let next = app.state::<crate::settings::SettingsStore>().update(serde_json::json!({
            "clipboard": {"capture": {"ocrPlugins": {"paddleV6": "removed"}}}
        }))?;
        super::settings::emit_settings_updated(&app, &next);
    }
    Ok(removed)
}

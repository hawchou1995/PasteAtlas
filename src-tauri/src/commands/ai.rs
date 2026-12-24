use std::path::Path;
use std::sync::Arc;

use clipboard_rs::{Clipboard, ClipboardContext};
use tauri::{AppHandle, State, WebviewWindow};

use crate::{
    ai,
    clipboard::WritebackGuard,
    core::{AppError, Result},
    db::DatabaseState,
};

fn require_clipboard(window: &WebviewWindow) -> Result<()> {
    if window.label() != crate::window::CLIPBOARD_WINDOW_LABEL {
        return Err(AppError::Other(anyhow::anyhow!(
            "Clipboard window required"
        )));
    }
    Ok(())
}

#[tauri::command]
pub async fn preview_ai_input(
    app: AppHandle,
    window: WebviewWindow,
    db: State<'_, DatabaseState>,
    id: String,
) -> Result<String> {
    require_clipboard(&window)?;
    ai::selected_text(&db.pool().await, &id)
        .await?
        .ok_or_else(|| ai::AiError::Input.localize(crate::i18n::current_language(&app)))
}

#[tauri::command]
pub async fn run_ai_action(
    app: AppHandle,
    window: WebviewWindow,
    db: State<'_, DatabaseState>,
    id: String,
    expected: String,
    request: ai::AiRequest,
) -> Result<String> {
    require_clipboard(&window)?;
    let lang = crate::i18n::current_language(&app);
    let text = ai::confirmed_text(&db.pool().await, &id, &expected, lang).await?;
    ai::complete(&text, request)
        .await
        .map_err(|err| err.localize(lang))
}

#[tauri::command]
pub async fn export_mcp_handoff(
    app: AppHandle,
    window: WebviewWindow,
    db: State<'_, DatabaseState>,
    id: String,
    expected: String,
    path: String,
) -> Result<()> {
    require_clipboard(&window)?;
    let lang = crate::i18n::current_language(&app);
    let text = ai::confirmed_text(&db.pool().await, &id, &expected, lang).await?;
    ai::export_handoff(Path::new(&path), &text).map_err(|err| err.localize(lang))
}

/// Copy only after the user explicitly clicks Copy. Suppress watcher history writeback.
#[tauri::command]
pub fn copy_ai_result(
    window: WebviewWindow,
    guard: State<'_, Arc<WritebackGuard>>,
    text: String,
) -> Result<()> {
    require_clipboard(&window)?;
    if text.trim().is_empty() || text.len() > 16 * 1024 {
        return Err(AppError::Clipboard("Invalid result length".into()));
    }
    let ctx =
        ClipboardContext::new().map_err(|_| AppError::Clipboard("Clipboard unavailable".into()))?;
    guard.suppress(crate::db::items::content_hash(
        crate::db::models::ClipboardKind::Text,
        &text,
    ));
    ctx.set_text(text)
        .map_err(|_| AppError::Clipboard("Clipboard write failed".into()))
}

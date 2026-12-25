use tauri::{AppHandle, WebviewWindow};
use crate::core::{AppError, Result};

#[tauri::command]
pub async fn recognize_clipboard_image(app: AppHandle, window: WebviewWindow, id: String) -> Result<String> {
    if window.label() != crate::window::CLIPBOARD_WINDOW_LABEL {
        return Err(AppError::Clipboard("Clipboard window required".into()));
    }
    crate::ocr::recognize(app, id).await
}

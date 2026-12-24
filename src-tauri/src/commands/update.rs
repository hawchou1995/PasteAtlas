use tauri::{AppHandle, WebviewWindow};

use crate::core::{AppError, Result};
use crate::update::{self, AppUpdateStatus, UpdateMetadata};
use crate::window;

#[tauri::command]
pub async fn get_update_status(app: AppHandle) -> AppUpdateStatus {
    update::status(&app).await
}

#[tauri::command]
pub async fn check_for_updates(app: AppHandle, webview: WebviewWindow) -> Result<AppUpdateStatus> {
    require_update_window(&webview)?;
    update::check(&app, update::CheckMode::Manual).await
}

#[tauri::command]
pub async fn download_update(
    app: AppHandle,
    webview: WebviewWindow,
    version: String,
) -> Result<UpdateMetadata> {
    require_update_window(&webview)?;
    update::download(&app, version).await
}

#[tauri::command]
pub async fn install_update(app: AppHandle, webview: WebviewWindow, version: String) -> Result<()> {
    require_update_window(&webview)?;
    update::install(&app, version)
}

#[tauri::command]
pub async fn skip_update_version(
    app: AppHandle,
    webview: WebviewWindow,
    version: String,
) -> Result<AppUpdateStatus> {
    require_update_window(&webview)?;
    update::skip(&app, version)
}

#[tauri::command]
pub async fn open_update_window(app: AppHandle) -> Result<()> {
    window::show_window(&app, window::UPDATE_WINDOW_LABEL)
}

fn require_update_window(webview: &WebviewWindow) -> Result<()> {
    if webview.label() != window::UPDATE_WINDOW_LABEL {
        return Err(AppError::Other(anyhow::anyhow!(
            "update actions require the update window"
        )));
    }
    Ok(())
}

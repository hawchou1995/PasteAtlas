use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State, WebviewWindow};
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};
use tokio::sync::Semaphore;
use zeroize::Zeroizing;

use crate::{
    cloud_sync::{self, WebDavRequest},
    commands::{reviewed_sync_items, ReviewedItem},
    core::{AppError, Result},
    db::DatabaseState,
    settings::SettingsStore,
    sync_s3::{self, S3Request},
    sync_drive::{self, DriveRequest},
};

static SYNC_WORKER: Semaphore = Semaphore::const_new(1);
fn permit() -> Result<tokio::sync::SemaphorePermit<'static>> {
    SYNC_WORKER.try_acquire().map_err(|_| AppError::Clipboard("Encrypted sync operation already running".into()))
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum SyncLocation {
    Local,
    WebDav { request: WebDavRequest },
    #[serde(rename = "s3")]
    S3 { request: S3Request },
    Drive { request: DriveRequest },
}

impl SyncLocation {
    fn reviewed_target(&self, upload: bool) -> Result<String> {
        match self {
            Self::Local => Ok("Local file selected in a system dialog".to_owned()),
            Self::WebDav { request } => request.reviewed_target(),
            Self::S3 { request } => request.reviewed_target(upload),
            Self::Drive { request } => request.reviewed_target(upload),
        }
    }
}

fn require_preference(window: &WebviewWindow) -> Result<()> {
    if window.label() != crate::window::PREFERENCE_WINDOW_LABEL {
        return Err(AppError::Clipboard("Preference window required".into()));
    }
    Ok(())
}

fn confirm(app: &AppHandle, message: String) -> bool {
    app.dialog().message(message)
        .title("Paste3000 · Encrypted sync / 加密同步")
        .kind(MessageDialogKind::Warning)
        .buttons(MessageDialogButtons::OkCancel)
        .blocking_show()
}

#[tauri::command]
pub async fn cloud_sync_export(
    app: AppHandle, window: WebviewWindow, db: State<'_, DatabaseState>,
    items: Vec<ReviewedItem>, passphrase: String, location: SyncLocation,
) -> Result<bool> {
    require_preference(&window)?;
    let _permit = permit()?;
    let passphrase = Zeroizing::new(passphrase);
    let pool = db.pool().await;
    let selected = reviewed_sync_items(&app, &pool, &items).await?;
    cloud_sync::validate_items(&selected)?;
    let target = location.reviewed_target(true)?;
    let text = selected.join("\n---\n");
    let message = format!("Only these selected text items will be encrypted before transfer. Do not include confidential or credential material.\n仅对以下选中的文本加密后传输，请勿包含机密内容或凭据。\n\nDestination / 目标: {target}\n\n{text}");
    if !confirm(&app, message) { return Ok(false); }
    // Re-read before derivation and transfer; no detached job or auto-upload.
    let selected = reviewed_sync_items(&app, &pool, &items).await?;
    let ciphertext = tauri::async_runtime::spawn_blocking(move || cloud_sync::seal(selected, &passphrase))
        .await.map_err(|_| cloud_sync::invalid())??;
    match location {
        SyncLocation::Local => {
            let filename = format!("paste3000-{}.paste3000sync", uuid::Uuid::new_v4());
            let Some(file) = app.dialog().file().add_filter("Encrypted Paste3000 snapshot", &["paste3000sync"])
                .set_file_name(filename).blocking_save_file() else { return Ok(false); };
            let path = file.into_path().map_err(|_| cloud_sync::invalid())?;
            reviewed_sync_items(&app, &pool, &items).await?;
            tauri::async_runtime::spawn_blocking(move || cloud_sync::save_file(&path, &ciphertext))
                .await.map_err(|_| cloud_sync::invalid())??;
        }
        remote => {
            reviewed_sync_items(&app, &pool, &items).await?;
            match remote {
                SyncLocation::WebDav { request } => cloud_sync::put_webdav(request, &ciphertext).await?,
                SyncLocation::S3 { request } => sync_s3::put_snapshot(request, &ciphertext).await?,
                SyncLocation::Drive { request } => sync_drive::put_snapshot(request, &ciphertext).await?,
                SyncLocation::Local => unreachable!(),
            }
        }
    }
    Ok(true)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncImportResult {
    approved: bool,
    appended: usize,
    skipped: usize,
}

/// Decrypt, show the exact texts, then append only after a separate explicit native confirmation.

#[tauri::command]
pub async fn cloud_sync_import(
    app: AppHandle, window: WebviewWindow, db: State<'_, DatabaseState>, passphrase: String, location: SyncLocation,
    target_group_id: Option<String>,
) -> Result<Option<SyncImportResult>> {
    require_preference(&window)?;
    let _permit = permit()?;
    let passphrase = Zeroizing::new(passphrase);
    let source = location.reviewed_target(false)?;
    let bytes = match location {
        SyncLocation::Local => {
            let Some(file) = app.dialog().file().add_filter("Encrypted Paste3000 snapshot", &["paste3000sync"])
                .blocking_pick_file() else { return Ok(None); };
            let path = file.into_path().map_err(|_| cloud_sync::invalid())?;
            tauri::async_runtime::spawn_blocking(move || cloud_sync::load_file(&path))
                .await.map_err(|_| cloud_sync::invalid())??
        }
        remote => {
            if !confirm(&app, format!("Download encrypted snapshot for local preview only?\n下载加密快照，仅在本地预览？\n{source}")) {
                return Ok(None);
            }
            match remote {
                SyncLocation::WebDav { request } => cloud_sync::get_webdav(request).await?,
                SyncLocation::S3 { request } => sync_s3::get_snapshot(request).await?,
                SyncLocation::Drive { request } => sync_drive::get_snapshot(request).await?,
                SyncLocation::Local => unreachable!(),
            }
        }
    };
    let texts = tauri::async_runtime::spawn_blocking(move || cloud_sync::open(&bytes, &passphrase))
        .await.map_err(|_| cloud_sync::invalid())??;
    let pool = db.pool().await;
    let expected_group = cloud_sync::group_name(&pool, target_group_id.as_deref()).await?;
    let target = expected_group.as_deref().unwrap_or("Ungrouped / 未分组");
    let text = texts.join("\n---\n");
    let approved = confirm(&app, format!(
        "Import only these texts into {target}? Existing rows will remain unchanged. Duplicates are skipped.\n仅将以下文本添加至 {target}？已有记录保持不变，跳过重复项。\n\n{text}"
    ));
    let appended = if approved {
        let settings = app.state::<SettingsStore>().snapshot();
        if settings.clipboard.filters.excluded_app_ids.iter().any(|id| id.eq_ignore_ascii_case(cloud_sync::IMPORT_SOURCE_ID)) {
            return Err(AppError::Clipboard("Encrypted import source is excluded by privacy settings".into()));
        }
        let appended = cloud_sync::append_snapshot(&pool, &texts, target_group_id.as_deref(), expected_group.as_deref()).await?;
        if appended > 0 {
            let _ = app.emit("clipboard://updated", serde_json::json!({"id": null, "deduplicated": false, "imported": true}));
        }
        appended
    } else { 0 };
    let skipped = if approved { texts.len() - appended } else { 0 };
    Ok(Some(SyncImportResult { approved, appended, skipped }))
}

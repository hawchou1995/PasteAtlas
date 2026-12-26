use std::{
    sync::{
        atomic::{AtomicBool, Ordering},
        Mutex,
    },
    time::Duration,
};

use anyhow::Context;
use chrono::{DateTime, Utc};
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_updater::{Update as TauriUpdate, UpdaterExt};
use url::Url;

use crate::core::{AppError, Result};
use crate::settings::{SettingsStore, Update as UpdateSettings, UpdateFrequency};

const UPDATE_PROGRESS_EVENT: &str = "update://progress";
const DEFAULT_STABLE_ENDPOINT: &str =
    "https://github.com/hawchou1995/Paste3000/releases/latest/download/latest.json";
const AUTO_CHECK_INITIAL_DELAY_SECONDS: u64 = 8;
const AUTO_CHECK_SETTINGS_REFRESH_SECONDS: u64 = 60 * 60;
const AUTO_CHECK_FAILURE_RETRY_SECONDS: u64 = 60 * 60;

pub struct UpdateState {
    current: Mutex<Option<PendingUpdate>>,
    busy: AtomicBool,
    manual_check_requested: AtomicBool,
}

struct PendingUpdate {
    update: TauriUpdate,
    metadata: UpdateMetadata,
    bytes: Option<Vec<u8>>,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppUpdateStatus {
    pub current_version: String,
    pub configured: bool,
    pub manual_check_requested: bool,
    pub update: Option<UpdateMetadata>,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateMetadata {
    pub current_version: String,
    pub version: String,
    pub date: Option<String>,
    pub body: Option<String>,
    pub target: String,
    pub download_url: String,
    pub downloaded: bool,
}

#[derive(Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDownloadProgress {
    pub downloaded: u64,
    pub total: Option<u64>,
    pub progress: Option<f64>,
}

#[derive(Clone, Copy)]
pub enum CheckMode {
    Manual,
    Auto,
}

impl UpdateState {
    pub fn new() -> Self {
        Self {
            current: Mutex::new(None),
            busy: AtomicBool::new(false),
            manual_check_requested: AtomicBool::new(false),
        }
    }

    pub fn request_manual_check(&self) {
        self.manual_check_requested.store(true, Ordering::Release);
    }

    pub fn take_manual_check_request(&self) -> bool {
        self.manual_check_requested.swap(false, Ordering::AcqRel)
    }

    fn snapshot(&self, current_version: String) -> AppUpdateStatus {
        let update = self.with_current(|current| {
            current.as_ref().map(|pending| {
                let mut metadata = pending.metadata.clone();
                metadata.downloaded = pending.bytes.is_some();
                metadata
            })
        });

        AppUpdateStatus {
            current_version,
            configured: public_key().is_some(),
            manual_check_requested: false,
            update,
        }
    }

    fn begin(&self) -> Result<OperationGuard<'_>> {
        self.busy
            .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
            .map_err(|_| {
                AppError::Other(anyhow::anyhow!(
                    "an update operation is already in progress"
                ))
            })?;
        Ok(OperationGuard(&self.busy))
    }

    fn set_update(&self, update: Option<PendingUpdate>) {
        self.with_current(|current| {
            *current = update;
        });
    }

    fn mark_downloaded(&self, version: &str, bytes: Vec<u8>) -> Result<UpdateMetadata> {
        self.with_current(|current| {
            let pending = current
                .as_mut()
                .ok_or_else(|| AppError::Other(anyhow::anyhow!("no update is ready")))?;

            if pending.metadata.version != version {
                return Err(AppError::Other(anyhow::anyhow!(
                    "the selected update is no longer current"
                )));
            }

            pending.bytes = Some(bytes);
            pending.metadata.downloaded = true;

            Ok(pending.metadata.clone())
        })
    }

    fn install_downloaded(&self, version: &str) -> Result<()> {
        self.with_current(|current| {
            let pending = current
                .as_mut()
                .ok_or_else(|| AppError::Other(anyhow::anyhow!("no update is ready")))?;

            if pending.metadata.version != version {
                return Err(AppError::Other(anyhow::anyhow!(
                    "the selected update is no longer current"
                )));
            }

            let bytes = pending
                .bytes
                .as_ref()
                .ok_or_else(|| AppError::Other(anyhow::anyhow!("update is not downloaded")))?;

            pending
                .update
                .install(bytes)
                .context("failed to install update")?;

            Ok(())
        })
    }

    fn with_current<R>(&self, f: impl FnOnce(&mut Option<PendingUpdate>) -> R) -> R {
        let mut guard = self.current.lock().unwrap_or_else(|poisoned| {
            log::error!("update state mutex poisoned, recovering");
            poisoned.into_inner()
        });
        f(&mut guard)
    }
}

struct OperationGuard<'a>(&'a AtomicBool);

impl Drop for OperationGuard<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// The trust root is a compile-time public key, never a runtime setting.
/// Unsigned development/CI builds have no network updater.
pub fn public_key() -> Option<&'static str> {
    option_env!("PASTEATLAS_UPDATE_PUBKEY")
        .map(str::trim)
        .filter(|key| !key.is_empty())
}

pub fn init(app: &AppHandle) {
    app.manage(UpdateState::new());
}

pub async fn status(app: &AppHandle) -> AppUpdateStatus {
    app.state::<UpdateState>()
        .snapshot(app.package_info().version.to_string())
}

pub async fn check(app: &AppHandle, mode: CheckMode) -> Result<AppUpdateStatus> {
    let Some(key) = public_key() else {
        return Ok(status(app).await);
    };
    if matches!(mode, CheckMode::Auto) && !should_auto_check(app) {
        return Ok(status(app).await);
    }
    let state = app.state::<UpdateState>();
    let _operation = state.begin()?;
    let settings = app.state::<SettingsStore>().snapshot();
    let updater = app
        .updater_builder()
        .pubkey(key)
        .endpoints(vec![DEFAULT_STABLE_ENDPOINT
            .parse()
            .context("invalid built-in update endpoint")?])
        .context("failed to configure update endpoint")?
        .timeout(Duration::from_secs(120))
        .build()
        .context("failed to build updater")?;

    let found = updater
        .check()
        .await
        .context("failed to check for updates")?;
    if let Some(update) = found {
        if !is_release_download(&update.download_url, &update.version) {
            return Err(AppError::Other(anyhow::anyhow!(
                "update package is not from the Paste3000 release channel"
            )));
        }
        let metadata = metadata_from_update(&update);
        let skipped = settings
            .update
            .skipped_version
            .as_deref()
            .is_some_and(|version| version == metadata.version);

        if skipped && matches!(mode, CheckMode::Auto) {
            state.set_update(None);
        } else {
            // Preserve an already verified payload only for the exact same signed artifact.
            state.with_current(|current| {
                let bytes = current
                    .as_mut()
                    .filter(|previous| {
                        previous.metadata.version == metadata.version
                            && previous.update.download_url == update.download_url
                            && previous.update.signature == update.signature
                    })
                    .and_then(|previous| previous.bytes.take());
                *current = Some(PendingUpdate {
                    update,
                    metadata,
                    bytes,
                });
            });
        }
    } else {
        state.set_update(None);
    }

    persist_last_checked_at(app);

    Ok(status(app).await)
}

pub async fn download(app: &AppHandle, version: String) -> Result<UpdateMetadata> {
    let state = app.state::<UpdateState>();
    let _operation = state.begin()?;
    let update = {
        state.with_current(|current| {
            let pending = current
                .as_ref()
                .ok_or_else(|| AppError::Other(anyhow::anyhow!("no update is ready")))?;

            if pending.metadata.version != version {
                return Err(AppError::Other(anyhow::anyhow!(
                    "the selected update is no longer current"
                )));
            }

            Ok(pending.update.clone())
        })?
    };

    let mut downloaded = 0_u64;
    let app_handle = app.clone();
    let bytes = update
        .download(
            move |chunk_len, total| {
                downloaded = downloaded.saturating_add(chunk_len as u64);
                emit_progress(&app_handle, downloaded, total);
            },
            || {},
        )
        .await
        .context("failed to download update")?;

    app.state::<UpdateState>().mark_downloaded(&version, bytes)
}

pub fn install(app: &AppHandle, version: String) -> Result<()> {
    let state = app.state::<UpdateState>();
    let _operation = state.begin()?;
    state.install_downloaded(&version)?;
    // The updater exits on Windows; on macOS restart explicitly after successful installation.
    #[cfg(target_os = "macos")]
    app.request_restart();
    Ok(())
}

pub fn skip(app: &AppHandle, version: String) -> Result<AppUpdateStatus> {
    let state = app.state::<UpdateState>();
    let _operation = state.begin()?;
    if !state.with_current(|current| {
        current
            .as_ref()
            .is_some_and(|pending| pending.metadata.version == version)
    }) {
        return Err(AppError::Other(anyhow::anyhow!(
            "the selected update is no longer current"
        )));
    }
    let patch = serde_json::json!({
        "update": {
            "skippedVersion": version,
        },
    });
    let next = app.state::<SettingsStore>().update(patch)?;
    crate::commands::emit_settings_updated(app, &next);
    app.state::<UpdateState>().set_update(None);

    Ok(app
        .state::<UpdateState>()
        .snapshot(app.package_info().version.to_string()))
}

pub fn schedule_auto_check(app: &AppHandle) {
    if public_key().is_none() {
        return;
    }
    let handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(AUTO_CHECK_INITIAL_DELAY_SECONDS)).await;

        loop {
            let delay = next_auto_check_delay(&handle);
            if !delay.is_zero() {
                tokio::time::sleep(delay).await;
                continue;
            }

            run_auto_check(&handle).await;
            tokio::time::sleep(Duration::from_secs(AUTO_CHECK_FAILURE_RETRY_SECONDS)).await;
        }
    });
}

async fn run_auto_check(app: &AppHandle) {
    match check(app, CheckMode::Auto).await {
        Ok(status)
            if status.update.is_some()
                && app.state::<SettingsStore>().snapshot().update.auto_check =>
        {
            if let Err(err) = crate::window::show_window(app, crate::window::UPDATE_WINDOW_LABEL) {
                log::warn!("show update window after automatic check failed: {err}");
            }
        }
        Ok(_) => {}
        Err(err) => {
            log::warn!("automatic update check failed: {err}");
        }
    }
}

fn metadata_from_update(update: &TauriUpdate) -> UpdateMetadata {
    UpdateMetadata {
        body: update.body.clone(),
        current_version: update.current_version.clone(),
        date: update.date.map(|date| {
            date.format(&time::format_description::well_known::Rfc3339)
                .unwrap_or_else(|_| date.to_string())
        }),
        download_url: update.download_url.to_string(),
        downloaded: false,
        target: update.target.clone(),
        version: update.version.clone(),
    }
}

fn is_release_download(url: &Url, version: &str) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("github.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.path().starts_with(&format!(
            "/hawchou1995/Paste3000/releases/download/v{version}/"
        ))
}

fn should_auto_check(app: &AppHandle) -> bool {
    next_auto_check_delay(app).is_zero()
}

fn next_auto_check_delay(app: &AppHandle) -> Duration {
    let settings = app.state::<SettingsStore>().snapshot();

    next_auto_check_delay_for_settings(&settings.update, Utc::now())
}

fn next_auto_check_delay_for_settings(settings: &UpdateSettings, now: DateTime<Utc>) -> Duration {
    let settings_refresh = Duration::from_secs(AUTO_CHECK_SETTINGS_REFRESH_SECONDS);

    if !settings.auto_check {
        return settings_refresh;
    }

    let Some(last_checked_at) = settings.last_checked_at.as_deref() else {
        return Duration::ZERO;
    };
    let Ok(last_checked_at) = chrono::DateTime::parse_from_rfc3339(last_checked_at) else {
        return Duration::ZERO;
    };

    let elapsed = now
        .signed_duration_since(last_checked_at.with_timezone(&Utc))
        .num_seconds();
    let remaining = frequency_seconds(settings.frequency).saturating_sub(elapsed);
    if remaining <= 0 {
        return Duration::ZERO;
    }

    Duration::from_secs(remaining as u64).min(settings_refresh)
}

fn frequency_seconds(frequency: UpdateFrequency) -> i64 {
    match frequency {
        UpdateFrequency::Daily => 24 * 60 * 60,
        UpdateFrequency::Weekly => 7 * 24 * 60 * 60,
        UpdateFrequency::Monthly => 30 * 24 * 60 * 60,
    }
}

fn persist_last_checked_at(app: &AppHandle) {
    let patch = serde_json::json!({
        "update": {
            "lastCheckedAt": Utc::now().to_rfc3339(),
        },
    });

    match app.state::<SettingsStore>().update(patch) {
        Ok(next) => crate::commands::emit_settings_updated(app, &next),
        Err(err) => log::warn!("persist update check timestamp failed: {err}"),
    }
}

fn emit_progress(app: &AppHandle, downloaded: u64, total: Option<u64>) {
    let progress = total.filter(|value| *value > 0).map(|value| {
        let ratio = downloaded as f64 / value as f64;
        ratio.clamp(0.0, 1.0)
    });

    if let Err(err) = app.emit(
        UPDATE_PROGRESS_EVENT,
        UpdateDownloadProgress {
            downloaded,
            total,
            progress,
        },
    ) {
        log::warn!("emit update progress failed: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn update_settings(
        auto_check: bool,
        frequency: UpdateFrequency,
        last_checked_at: Option<String>,
    ) -> UpdateSettings {
        UpdateSettings {
            auto_check,
            frequency,
            include_beta: false,
            include_nightly: false,
            last_checked_at,
            skipped_version: None,
        }
    }

    fn fixed_now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-06-30T12:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }

    #[test]
    fn auto_check_delay_uses_settings_refresh_when_disabled() {
        let settings = update_settings(false, UpdateFrequency::Daily, None);

        assert_eq!(
            next_auto_check_delay_for_settings(&settings, fixed_now()),
            Duration::from_secs(AUTO_CHECK_SETTINGS_REFRESH_SECONDS)
        );
    }

    #[test]
    fn auto_check_delay_is_due_without_previous_check() {
        let settings = update_settings(true, UpdateFrequency::Daily, None);

        assert_eq!(
            next_auto_check_delay_for_settings(&settings, fixed_now()),
            Duration::ZERO
        );
    }

    #[test]
    fn auto_check_delay_uses_configured_frequency() {
        let now = fixed_now();
        let last_checked_at = (now - chrono::Duration::hours(24)).to_rfc3339();
        let daily = update_settings(true, UpdateFrequency::Daily, Some(last_checked_at.clone()));
        let weekly = update_settings(true, UpdateFrequency::Weekly, Some(last_checked_at));

        assert_eq!(
            next_auto_check_delay_for_settings(&daily, now),
            Duration::ZERO
        );
        assert_eq!(
            next_auto_check_delay_for_settings(&weekly, now),
            Duration::from_secs(AUTO_CHECK_SETTINGS_REFRESH_SECONDS)
        );
    }

    #[test]
    fn auto_check_delay_sleeps_until_due_when_within_refresh_window() {
        let now = fixed_now();
        let last_checked_at = (now - chrono::Duration::minutes(23 * 60 + 30)).to_rfc3339();
        let settings = update_settings(true, UpdateFrequency::Daily, Some(last_checked_at));

        assert_eq!(
            next_auto_check_delay_for_settings(&settings, now),
            Duration::from_secs(30 * 60)
        );
    }

    #[test]
    fn stable_endpoint_targets_paste3000_repository() {
        assert_eq!(
            DEFAULT_STABLE_ENDPOINT,
            "https://github.com/hawchou1995/Paste3000/releases/latest/download/latest.json"
        );
        assert!(!DEFAULT_STABLE_ENDPOINT.contains("/PasteAtlas/"));
    }

    #[test]
    fn release_download_is_bound_to_repo_and_version() {
        let valid = "https://github.com/hawchou1995/Paste3000/releases/download/v0.3.0/Paste3000-v0.3.0-windows-x86_64.exe";
        assert!(is_release_download(&Url::parse(valid).unwrap(), "0.3.0"));
        assert!(!is_release_download(&Url::parse(valid).unwrap(), "0.3.1"));
        for invalid in [
            "http://github.com/hawchou1995/Paste3000/releases/download/v0.3.0/Paste3000-v0.3.0-windows-x86_64.exe",
            "https://example.com/hawchou1995/Paste3000/releases/download/v0.3.0/Paste3000-v0.3.0-windows-x86_64.exe",
            "https://github.com/hawchou1995/PasteAtlas/releases/download/v0.3.0/PasteAtlas.exe",
            "https://github.com/hawchou1995/PasteAtlas/releases/download/v0.3.0/Paste3000-v0.3.0-windows-x86_64.exe",
            "https://github.com/hawchou1995/Other/releases/download/v0.3.0/Paste3000-v0.3.0-windows-x86_64.exe",
            "https://github.com/hawchou1995/Paste3000-archive/releases/download/v0.3.0/Paste3000-v0.3.0-windows-x86_64.exe",
            "https://github.com:8443/hawchou1995/Paste3000/releases/download/v0.3.0/Paste3000-v0.3.0-windows-x86_64.exe",
            "https://user@github.com/hawchou1995/Paste3000/releases/download/v0.3.0/Paste3000-v0.3.0-windows-x86_64.exe",
            "https://github.com/hawchou1995/Paste3000/releases/download/v0.3.0/Paste3000-v0.3.0-windows-x86_64.exe?download=1",
            "https://github.com/hawchou1995/Paste3000/releases/download/v0.3.0/Paste3000-v0.3.0-windows-x86_64.exe#fragment",
        ] {
            assert!(
                !is_release_download(&Url::parse(invalid).unwrap(), "0.3.0"),
                "unexpectedly accepted {invalid}"
            );
        }
    }

    #[test]
    fn manual_check_intent_is_consumed_once_and_survives_read_only_status() {
        let state = UpdateState::new();
        assert!(!state.take_manual_check_request());
        state.request_manual_check();
        assert!(!state.snapshot("0.3.2".to_string()).manual_check_requested);
        assert!(state.take_manual_check_request());
        assert!(!state.take_manual_check_request());
    }

    #[test]
    fn operations_are_serialized_and_recover_after_drop() {
        let state = UpdateState::new();
        let operation = state.begin().unwrap();
        assert!(state.begin().is_err());
        drop(operation);
        assert!(state.begin().is_ok());
    }
}

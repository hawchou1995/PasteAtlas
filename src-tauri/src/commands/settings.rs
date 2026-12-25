use std::io::Read;
use std::path::Path;

use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;

use crate::core::Result;
use crate::settings::{CategoryRule, CompiledRules, Settings, SettingsStore};
use crate::{admin, autostart, shortcut, tray, window};

/// 与前端 `src/constants/events.ts` 的 `TAURI_EVENT.SETTINGS_UPDATED` 一一对应。
const SETTINGS_UPDATED_EVENT: &str = "settings://updated";

#[tauri::command]
pub async fn get_settings(app: AppHandle) -> Result<Settings> {
    Ok(app.state::<SettingsStore>().snapshot())
}

/// 暂停当前全局快捷键注册；用于前端录入快捷键期间避免旧绑定被触发。
#[tauri::command]
pub async fn suspend_global_shortcuts(app: AppHandle) -> Result<()> {
    shortcut::suspend(&app)
}

/// 按当前设置快照恢复全局快捷键注册；录入结束、取消或失焦时调用。
#[tauri::command]
pub async fn resume_global_shortcuts(app: AppHandle) -> Result<()> {
    shortcut::resume(&app)
}

/// 用 JSON patch 深度合并到现设置。返回合并后的完整快照。
/// 若 `shortcuts` 段被改动，会顺带重注册全局快捷键；
/// 若 `general.trayIcon` 或 `appearance.language` 被改动，重建托盘菜单/显隐。
#[tauri::command]
pub async fn update_settings(app: AppHandle, patch: serde_json::Value) -> Result<Settings> {
    let patch_obj = patch.as_object();
    let touches_shortcuts = patch_obj
        .map(|m| m.contains_key("shortcuts"))
        .unwrap_or(false);
    let touches_tray = patch_obj
        .map(|m| {
            m.get("general")
                .and_then(|v| v.as_object())
                .is_some_and(|g| g.contains_key("trayIcon"))
                || m.get("appearance")
                    .and_then(|v| v.as_object())
                    .is_some_and(|a| a.contains_key("language"))
        })
        .unwrap_or(false);
    let touches_run_as_admin = patch_obj
        .map(|m| {
            m.get("general")
                .and_then(|v| v.as_object())
                .is_some_and(|g| g.contains_key("runAsAdmin"))
        })
        .unwrap_or(false);

    // Validate target existence when editing rules; settings import/rebase may contain
    // stale targets, which are safely ignored during capture until reassigned.
    if let Some(value) = patch.pointer("/clipboard/categoryRules") {
        let rules: Vec<CategoryRule> = serde_json::from_value(value.clone())
            .map_err(|_| anyhow::anyhow!("invalid category rules"))?;
        let pool = app.state::<crate::db::DatabaseState>().pool().await;
        let ids = sqlx::query_scalar::<_, String>("SELECT id FROM clipboard_groups")
            .fetch_all(&pool)
            .await
            .map_err(anyhow::Error::from)?;
        if rules.iter().any(|rule| !ids.contains(&rule.group_id)) {
            return Err(anyhow::anyhow!("category rule target does not exist").into());
        }
    }
    let next = app.state::<SettingsStore>().update(patch)?;

    if touches_shortcuts {
        if let Err(err) = shortcut::apply(&app, &next.shortcuts) {
            log::warn!("re-apply shortcuts after settings update failed: {err}");
        }
    }

    if touches_tray {
        if let Err(err) = tray::apply(&app, &next) {
            log::warn!("re-apply tray after settings update failed: {err}");
        }
    }

    if touches_run_as_admin {
        admin::sync_scheduled_task(next.general.run_as_admin);
    }

    emit_settings_updated(&app, &next);

    Ok(next)
}

/// Validate a local theme draft without modifying preferences.
#[tauri::command]
pub async fn validate_theme_css(css: String) -> Result<crate::settings::ValidatedThemeCss> {
    crate::settings::validate_theme_css(&css)
}

fn is_theme_css_path(path: &Path) -> bool {
    path.extension()
        .and_then(|value| value.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("css"))
}

fn read_theme_css(reader: impl Read) -> anyhow::Result<String> {
    let limit = crate::settings::MAX_THEME_CSS_BYTES;
    let mut css = String::new();
    reader.take(limit as u64 + 1).read_to_string(&mut css)?;
    if css.len() > limit {
        anyhow::bail!("theme CSS exceeds 16 KiB");
    }
    Ok(css.trim_start_matches('\u{feff}').to_owned())
}

/// Read only the local CSS file picked in a native user dialog.
#[tauri::command]
pub async fn import_theme_css(app: AppHandle) -> Result<Option<String>> {
    let Some(selection) = app
        .dialog()
        .file()
        .add_filter("CSS", &["css"])
        .blocking_pick_file()
    else {
        return Ok(None);
    };
    let path = selection
        .into_path()
        .map_err(|_| anyhow::anyhow!("invalid theme file"))?;
    if !is_theme_css_path(&path) {
        return Err(anyhow::anyhow!("theme file must end in .css").into());
    }
    let css = tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<String> {
        if !std::fs::symlink_metadata(&path)?.is_file() {
            anyhow::bail!("theme file must be a regular file");
        }
        let file = std::fs::File::open(path)?;
        if !file.metadata()?.is_file() {
            anyhow::bail!("theme file must be a regular file");
        }
        read_theme_css(file)
    })
    .await
    .map_err(anyhow::Error::from)??;
    Ok(Some(css))
}

/// Export a validated draft only to the destination the user selects.
#[tauri::command]
pub async fn export_theme_css(app: AppHandle, css: String) -> Result<bool> {
    crate::settings::validate_theme_css(&css)?;
    let Some(selection) = app
        .dialog()
        .file()
        .add_filter("CSS", &["css"])
        .set_file_name("clipboard-theme.css")
        .blocking_save_file()
    else {
        return Ok(false);
    };
    let path = selection
        .into_path()
        .map_err(|_| anyhow::anyhow!("invalid theme destination"))?;
    if !is_theme_css_path(&path) {
        return Err(anyhow::anyhow!("theme file must end in .css").into());
    }
    tauri::async_runtime::spawn_blocking(move || -> anyhow::Result<()> {
        match std::fs::symlink_metadata(&path) {
            Ok(metadata) if !metadata.is_file() => {
                anyhow::bail!("theme destination must be a regular file")
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(err.into()),
        }
        std::fs::write(path, css)?;
        Ok(())
    })
        .await
        .map_err(anyhow::Error::from)??;
    Ok(true)
}

/// Preview ordered rules against explicitly supplied sample text; no clipboard access.
#[tauri::command]
pub async fn preview_category_rules(rules: Vec<CategoryRule>, sample: String) -> Result<Option<usize>> {
    CompiledRules::compile(&rules)?.first_match(&sample)
}

/// 恢复所有设置默认值，保留历史记录与资源文件。
#[tauri::command]
pub async fn reset_settings(app: AppHandle) -> Result<Settings> {
    let next = app.state::<SettingsStore>().reset()?;

    apply_reset_side_effects(&app, &next);
    emit_settings_updated(&app, &next);

    Ok(next)
}

/// 重置后按默认设置同步系统级副作用，失败只记日志，不回滚已落盘设置。
fn apply_reset_side_effects(app: &AppHandle, settings: &Settings) {
    if let Err(err) = autostart::set_enabled(app, settings.general.auto_start) {
        log::warn!("reset autostart failed: {err}");
    }

    if let Err(err) = shortcut::apply(app, &settings.shortcuts) {
        log::warn!("reset shortcuts failed: {err}");
    }

    if let Err(err) = tray::apply(app, settings) {
        log::warn!("reset tray failed: {err}");
    }

    if let Err(err) = window::show_taskbar_icon(app, settings.general.dock_icon) {
        log::warn!("reset taskbar icon failed: {err}");
    }

    admin::sync_scheduled_task(settings.general.run_as_admin);
}

/// 广播最新设置快照给所有前端窗口。
pub(crate) fn emit_settings_updated(app: &AppHandle, settings: &Settings) {
    if let Err(err) = app.emit(SETTINGS_UPDATED_EVENT, settings) {
        log::warn!("emit settings updated event failed: {err}");
    }
}

#[cfg(test)]
mod theme_file_tests {
    use super::*;

    #[test]
    fn theme_file_import_bounds_and_encoding() {
        let css = b"\xef\xbb\xbf:root { --atlas-base: #123; }";
        assert_eq!(
            read_theme_css(css.as_slice()).unwrap(),
            ":root { --atlas-base: #123; }"
        );
        let over_limit = vec![b' '; crate::settings::MAX_THEME_CSS_BYTES + 1];
        assert!(read_theme_css(over_limit.as_slice()).is_err());
        assert!(read_theme_css(&[0xff_u8][..]).is_err());
        assert!(is_theme_css_path(Path::new("sample.CSS")));
        assert!(!is_theme_css_path(Path::new("sample.txt")));
        assert!(!is_theme_css_path(Path::new("sample.css.exe")));
    }
}

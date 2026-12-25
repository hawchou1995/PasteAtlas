mod admin;
mod ai;
mod autostart;
mod backup;
mod clipboard;
mod cloud_sync;
mod commands;
mod core;
mod db;
mod drag_out;
mod i18n;
#[cfg(target_os = "windows")]
mod keyboard;
mod keystroke;
mod menu;
#[cfg(target_os = "windows")]
mod mouse;
mod ocr;
mod settings;
mod sync_s3;
mod sync_drive;
#[cfg(test)]
mod sync_baidu;
mod shortcut;
mod tray;
mod update;
mod window;

use anyhow::Context;

use tauri::{Manager, WindowEvent};
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};

#[derive(Clone, Copy, PartialEq, Eq)]
enum StartupStatus {
    Pending,
    Ready,
    Failed,
}

struct StartupReady(tokio::sync::watch::Sender<StartupStatus>);

impl Default for StartupReady {
    fn default() -> Self {
        Self(tokio::sync::watch::channel(StartupStatus::Pending).0)
    }
}

fn startup_ready(app: &tauri::AppHandle) -> bool {
    app.try_state::<StartupReady>()
        .map(|state| *state.inner().0.borrow() == StartupStatus::Ready)
        .unwrap_or(false)
}

async fn await_startup_ready(app: &tauri::AppHandle) -> bool {
    let Some(state) = app.try_state::<StartupReady>() else {
        return false;
    };
    await_startup_status(state.inner().0.subscribe()).await
}

async fn await_startup_status(mut status: tokio::sync::watch::Receiver<StartupStatus>) -> bool {
    let ready = status.wait_for(|status| *status != StartupStatus::Pending).await;
    ready.map(|status| *status == StartupStatus::Ready).unwrap_or(false)
}

fn startup_exit_code(status: StartupStatus, runtime_code: i32) -> i32 {
    if status == StartupStatus::Failed {
        1
    } else {
        runtime_code
    }
}

#[cfg(test)]
mod startup_tests {
    use super::*;

    #[test]
    fn startup_failure_is_reported_even_when_runtime_returns_success() {
        let state = StartupReady::default();
        let observed = state.0.subscribe();
        state.0.send_replace(StartupStatus::Failed);
        // The final state remains readable after the app has dropped its sender.
        drop(state);
        assert_eq!(startup_exit_code(*observed.borrow(), 0), 1);
        assert_eq!(startup_exit_code(*observed.borrow(), 1), 1);
    }

    #[test]
    fn pending_and_ready_preserve_runtime_exit_code() {
        for status in [StartupStatus::Pending, StartupStatus::Ready] {
            for code in [0, 1, 7, -1] {
                assert_eq!(startup_exit_code(status, code), code);
            }
        }
    }

    #[tokio::test]
    async fn activation_waits_for_successful_startup() {
        let state = StartupReady::default();
        let pending = tokio::spawn(await_startup_status(state.0.subscribe()));
        tokio::task::yield_now().await;
        assert!(!pending.is_finished());
        state.0.send_replace(StartupStatus::Ready);
        assert!(pending.await.unwrap());
        assert!(await_startup_status(state.0.subscribe()).await);
    }

    #[tokio::test]
    async fn activation_is_suppressed_for_failed_startup() {
        let state = StartupReady::default();
        let pending = tokio::spawn(await_startup_status(state.0.subscribe()));
        tokio::task::yield_now().await;
        assert!(!pending.is_finished());
        state.0.send_replace(StartupStatus::Failed);
        assert!(!pending.await.unwrap());
        assert!(!await_startup_status(state.0.subscribe()).await);
    }
}

const STORAGE_ERROR_TITLE: &str = "Paste3000 — 数据目录不可用 / Storage unavailable";

// A hidden Windows launch (STARTF_USESHOWWINDOW / SW_HIDE) can hide the first
// native message box even though the non-blocking dialog API successfully creates
// it. Restore only our own exact startup-error dialog, never the ordinary UI.
#[cfg(target_os = "windows")]
fn ensure_storage_error_visible() {
    use std::{thread, time::{Duration, Instant}};
    use winapi::um::{
        processthreadsapi::GetCurrentProcessId,
        winuser::{FindWindowW, GetWindowThreadProcessId, IsWindowVisible, ShowWindowAsync, SW_SHOWNORMAL},
    };

    thread::spawn(|| {
        let class: Vec<u16> = "#32770".encode_utf16().chain(std::iter::once(0)).collect();
        let title: Vec<u16> = STORAGE_ERROR_TITLE.encode_utf16().chain(std::iter::once(0)).collect();
        let deadline = Instant::now() + Duration::from_secs(10);
        let own_pid = unsafe { GetCurrentProcessId() };
        while Instant::now() < deadline {
            // The UTF-16 strings are NUL-terminated and live for this entire call.
            // Only a window belonging to this process is eligible for restoration.
            unsafe {
                let dialog = FindWindowW(class.as_ptr(), title.as_ptr());
                if !dialog.is_null() {
                    let mut owner = 0;
                    GetWindowThreadProcessId(dialog, &mut owner);
                    if owner == own_pid {
                        if IsWindowVisible(dialog) != 0 {
                            return;
                        }
                        ShowWindowAsync(dialog, SW_SHOWNORMAL);
                    }
                }
            }
            thread::sleep(Duration::from_millis(50));
        }
        log::warn!("storage error dialog visibility was not confirmed");
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    admin::handle_startup_auto_elevation();

    // Webview target 把日志回灌到前端 devtools console，只在 dev 启用；
    // 生产环境只落 LogDir 文件；Stdout 仅在 debug 启用，避免 Windows Release stdout 缓冲区阻塞，也避免向用户的 webview console 喷日志。
    let mut log_targets = vec![tauri_plugin_log::Target::new(
        tauri_plugin_log::TargetKind::LogDir { file_name: None },
    )];
    if cfg!(debug_assertions) {
        log_targets.push(tauri_plugin_log::Target::new(
            tauri_plugin_log::TargetKind::Stdout,
        ));
        log_targets.push(tauri_plugin_log::Target::new(
            tauri_plugin_log::TargetKind::Webview,
        ));
    }

    let log_plugin = tauri_plugin_log::Builder::new()
        .level(if cfg!(debug_assertions) {
            log::LevelFilter::Debug
        } else {
            log::LevelFilter::Info
        })
        .targets(log_targets)
        .build();

    // Keep the terminal startup status independently of the app. The Wry
    // 2.11.3 event loop can discard a requested nonzero exit code; the watch
    // receiver remains readable even after normal Tauri exit cleanup.
    let startup = StartupReady::default();
    let startup_result = startup.0.subscribe();
    let builder = tauri::Builder::default()
        .manage(startup)
        .plugin(tauri_plugin_single_instance::init(
            |app_handle, argv, _cwd| {
                // Windows single-instance 2.4.2 calls this synchronously from WM_COPYDATA.
                // Returning before creating/reopening WebViews avoids blocking the sender
                // and prevents reentrant WebView creation inside the message callback.
                let app = app_handle.clone();
                log::info!("single-instance activation queued");
                tauri::async_runtime::spawn(async move {
                    static ACTIVATION: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
                    let _guard = ACTIVATION.lock().await;
                    if !await_startup_ready(&app).await {
                        // Do not drop normal launches racing setup; only discard failed startup.
                        log::info!("single-instance activation suppressed: startup failed");
                        return;
                    }
                    let result = if let Some(path) = backup::backup_path_from_args(&argv) {
                        backup::emit_received_backup(&app, path, backup::BackupReceiveSource::OpenFile)
                    } else {
                        show_default_foreground_window(&app)
                    };
                    if let Err(err) = result { log::error!("single-instance activation failed: {err:?}"); }
                    else { log::info!("single-instance activation completed"); }
                });
            },
        ))
        .plugin(log_plugin)
        .plugin(tauri_plugin_os::init())
        .plugin(tauri_plugin_global_shortcut::Builder::new().build());

    #[cfg(target_os = "macos")]
    let builder = builder.plugin(tauri_plugin_macos_permissions::init());

    let builder = if let Some(key) = update::public_key() {
        builder.plugin(tauri_plugin_updater::Builder::new().pubkey(key).build())
    } else {
        builder
    };


    let commands: fn(tauri::ipc::Invoke<tauri::Wry>) -> bool = tauri::generate_handler![
        commands::get_run_as_admin_status,
        commands::set_run_as_admin,
        commands::restart_as_admin,
        commands::read_clipboard,
        commands::preview_ai_input,
        commands::save_ocr_layout,
        commands::recognize_clipboard_image,
        commands::recognize_image_selection,
        commands::select_image_text,
        commands::close_image_selection,
        commands::recognize_cloud_ocr,
        commands::get_paddle_ocr_status,
        commands::install_paddle_ocr_pack,
        commands::uninstall_paddle_ocr_pack,
        commands::run_ai_action,
        commands::export_mcp_handoff,
        commands::mcp_publish_share,
        commands::mcp_preview_items,
        commands::cloud_sync_export,
        commands::cloud_sync_import,
        commands::mcp_apply_move,
        commands::mcp_read_proposal,
        commands::mcp_finish_proposal,
        commands::mcp_revoke_share,
        commands::copy_ai_result,
        commands::list_clipboard_items,
        commands::open_external_url,
        commands::list_clipboard_groups,
        commands::create_clipboard_group,
        commands::update_clipboard_group,
        commands::update_clipboard_groups_layout,
        commands::delete_clipboard_group,
        commands::import_clipboard_group_svg,
        commands::get_clipboard_item,
        commands::list_clipboard_apps,
        commands::list_all_apps,
        commands::add_clipboard_app_from_path,
        commands::delete_unreferenced_clipboard_apps,
        commands::get_clipboard_preview_payload,
        commands::play_copy_sound,
        commands::get_clipboard_image_path,
        commands::get_clipboard_app_icon_path,
        commands::save_clipboard_image_to_file,
        commands::get_file_icon_path,
        commands::write_to_clipboard,
        commands::paste_clipboard_item,
        commands::start_drag_clipboard_item,
        commands::toggle_clipboard_item_favorite,
        commands::toggle_clipboard_item_pinned,
        commands::delete_clipboard_item,
        commands::clear_clipboard_items,
        commands::update_clipboard_item_note,
        commands::update_clipboard_item_group,
        commands::open_clipboard_item_link,
        commands::reveal_clipboard_item,
        commands::show_window,
        commands::hide_window,
        commands::show_context_submenu,
        commands::hide_context_submenu,
        commands::hide_context_menus,
        commands::get_context_menu_payload,
        commands::get_context_submenu_payload,
        commands::toggle_window,
        commands::notify_window_ready,
        commands::set_window_dirty,
        commands::acquire_window_keepalive,
        commands::release_window_keepalive,
        commands::get_window_lifecycle_snapshot,
        commands::open_preference_with_highlight,
        commands::take_pending_preference_highlight,
        commands::open_update_window,
        commands::open_onboarding,
        commands::set_onboarding_step,
        commands::finish_onboarding,
        commands::detect_legacy_data,
        commands::import_legacy_data,
        commands::show_taskbar_icon,
        commands::position_window,
        commands::set_clipboard_window_pinned,
        commands::set_clipboard_window_auto_hide_suspended,
        commands::set_clipboard_window_editing,
        commands::show_clipboard_preview,
        commands::close_clipboard_preview,
        commands::get_clipboard_preview_state,
        commands::get_settings,
        commands::preview_category_rules,
        commands::validate_theme_css,
        commands::import_theme_css,
        commands::export_theme_css,
        commands::suspend_global_shortcuts,
        commands::resume_global_shortcuts,
        commands::update_settings,
        commands::reset_settings,
        commands::export_history_backup,
        commands::inspect_history_backup,
        commands::take_pending_backup,
        commands::import_history_backup,
        commands::get_storage_usage,
        commands::get_storage_location,
        commands::change_storage_location,
        commands::reset_storage_location,
        commands::clean_resource_cache,
        commands::open_preference_directory,
        commands::get_autostart,
        commands::set_autostart,
        commands::is_launched_via_autostart,
        commands::get_update_status,
        commands::check_for_updates,
        commands::download_update,
        commands::install_update,
        commands::skip_update_version,
        menu::clipboard_item::popup_clipboard_item_menu,
    ];
    let runtime_code = builder
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(core::prevent_default::init())
        .invoke_handler(move |invoke: tauri::ipc::Invoke<tauri::Wry>| {
            if !startup_ready(invoke.message.webview().app_handle()) {
                invoke.resolver.reject("Application startup is not ready");
                return true;
            }
            commands(invoke)
        })
        .on_menu_event(|app, event| {
            if startup_ready(app) {
                menu::clipboard_item::handle_menu_event(app, event.id().as_ref());
            }
        })
        .setup(move |app| {
            let handle = app.handle().clone();

            // No configured webview is created automatically (create=false). Resolve the
            // storage pointer before initializing any settings, database, watcher or UI.
            if let Err(err) = core::paths::app_data_dir(&handle) {
                log::error!("storage startup preflight failed: {err:?}");
                handle.state::<StartupReady>().inner().0.send_replace(StartupStatus::Failed);
                let exit_handle = handle.clone();
                handle.dialog()
                    .message(format!(
                        "无法打开 Paste3000 的数据目录。请恢复原数据目录或修复存储配置后重新启动。程序没有切换到默认目录，也没有初始化新的剪贴板数据库。\n\nCould not open the Paste3000 data folder. Restore the configured folder and restart. No fallback history has been initialized.\n\n{err:#}"
                    ))
                    .title(STORAGE_ERROR_TITLE)
                    .kind(MessageDialogKind::Error)
                    .show(move |_| exit_handle.exit(1));
                #[cfg(target_os = "windows")]
                ensure_storage_error_visible();
                return Ok(());
            }

            // macOS：plugin 必须在 to_panel 前注册。
            #[cfg(target_os = "macos")]
            window::macos::register_plugin(&handle);

            let window_state_store = window::WindowStateStore::new(&handle).map_err(|err| {
                log::error!("window state store initialization failed: {err:?}");
                err
            })?;
            handle.manage(window_state_store);

            handle.manage(window::lifecycle::WindowLifecycleManager::new());
            update::init(&handle);
            if commands::revoke_local_share(&handle).is_err() {
                log::warn!("could not discard previous local MCP grant");
            }

            let settings = settings::init(&handle).map_err(|err| {
                log::error!("settings initialization failed: {err:?}");
                err
            })?;

            let handle_db = handle.clone();
            tauri::async_runtime::block_on(async move {
                let pool = db::init(&handle_db).await.map_err(|err| {
                    log::error!("database initialization failed: {err:?}");
                    err
                })?;
                handle_db.manage(db::DatabaseState::new(pool));
                clipboard::init(&handle_db)?;
                Ok::<_, anyhow::Error>(())
            })?;

            shortcut::init(&handle, &settings.shortcuts).map_err(|err| {
                log::error!("global shortcut initialization failed: {err:?}");
                err
            })?;

            autostart::init(&handle).map_err(|err| {
                log::error!("autostart initialization failed: {err:?}");
                err
            })?;
            if let Err(err) = autostart::sync_enabled(&handle, settings.general.auto_start) {
                log::warn!("autostart setting sync failed: {err}");
            }

            // Use the exact declared window configuration, but only after the data
            // services are initialized. A failed preflight never creates a webview.
            let clipboard_config = handle.config().app.windows.iter()
                .find(|config| config.label == window::CLIPBOARD_WINDOW_LABEL)
                .context("clipboard window configuration missing")?;
            tauri::WebviewWindowBuilder::from_config(&handle, clipboard_config)?
                .build().map_err(|err| {
                    log::error!("clipboard window creation failed: {err:?}");
                    err
                })?;

            if let Err(err) = tray::init(&handle, &settings) {
                log::error!("tray initialization failed: {err:?}");
            }

            // 平台剪贴板窗口初始化：macOS 转 NSPanel
            #[cfg(target_os = "macos")]
            if let Err(err) = window::macos::setup_clipboard_panel(&handle) {
                log::error!("setup clipboard NSPanel failed: {err:?}");
            }

            menu::clipboard_item::init(&handle);

            #[cfg(target_os = "windows")]
            menu::context_window::init(&handle);

            handle.state::<StartupReady>().inner().0.send_replace(StartupStatus::Ready);
            log::info!("application startup ready");

            if !settings.onboarding.completed {
                if let Err(err) = window::open_onboarding(&handle) {
                    log::error!("open onboarding window failed: {err:?}");
                }
            }

            // Only signed builds schedule opt-in automatic checks.
            update::schedule_auto_check(&handle);

            // Windows 冷启动文件关联：第一个实例从自身启动参数里取 `.pasteatlasbak` 路径。
            // 已运行时双击由 `single_instance` 回调处理；此处覆盖应用未启动时双击的冷启动场景，
            // 否则路径会被丢弃——程序被唤起但偏好窗口不弹。macOS 走 `RunEvent::Opened`，不经此路。
            #[cfg(target_os = "windows")]
            if let Some(path) = backup::backup_path_from_args(&std::env::args().collect::<Vec<_>>())
            {
                if let Err(err) = backup::emit_received_backup(
                    &handle,
                    path,
                    backup::BackupReceiveSource::OpenFile,
                ) {
                    log::error!("receive backup from launch args failed: {err:?}");
                }
            }

            Ok(())
        })
        .on_window_event(|window, event| {
            if !startup_ready(window.app_handle()) {
                return;
            }
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window::intercept_close_request(window) {
                    api.prevent_close();
                }
            }
        })
        .build(tauri::generate_context!())
        .expect("error while running tauri application")
        .run_return(|app_handle, event| {
            if !startup_ready(app_handle) {
                // Includes ExitRequested: do not save any partial window state or grants.
                return;
            }
            // macOS 冷启动文件关联：`RunEvent::Ready` 早于系统投递的 `Opened`（多数情况），
            // 但二者顺序不保证。两端都经 backup 模块的就绪闸协调，谁先到都不会在未就绪时建窗。
            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Ready = &event {
                backup::mark_app_ready(app_handle);
            }

            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Reopen {
                has_visible_windows,
                ..
            } = event
            {
                window::handle_reopen(app_handle, has_visible_windows);
            }

            #[cfg(target_os = "macos")]
            if let tauri::RunEvent::Opened { urls } = &event {
                // 处理体整体包 catch_unwind：本回调由 tao 从 ObjC `application:openURLs:`
                // 经 `extern "C"` 边界同步调用，任何 panic 都无法 unwind（`panic_cannot_unwind`）
                // 而直接 abort。即便就绪闸已规避主要 panic 源，这里仍兜底杜绝进程崩溃。
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    for url in urls {
                        if url.scheme() != "file" {
                            continue;
                        }
                        let Ok(path) = url.to_file_path() else {
                            continue;
                        };
                        if !backup::is_backup_path(&path) {
                            continue;
                        }
                        backup::handle_open_file(
                            app_handle,
                            path,
                            backup::BackupReceiveSource::OpenFile,
                        );
                        break;
                    }
                }));

                if result.is_err() {
                    log::error!("panic while handling Opened event (caught at C boundary)");
                }
            }

            // 退出前保存所有窗口几何，兜住「调整大小后不关窗直接退出」的场景。
            if let tauri::RunEvent::ExitRequested { .. } = event {
                window::save_all_window_states(app_handle);
                if commands::revoke_local_share(app_handle).is_err() {
                    log::warn!("could not revoke local MCP grant before exit");
                }
            }
        });
    // run_return still delivers RunEvent::Exit and performs Tauri cleanup.
    // Only a known failed preflight overrides the underlying event-loop code.
    let final_code = startup_exit_code(*startup_result.borrow(), runtime_code);
    std::process::exit(final_code);
}

fn show_default_foreground_window(app_handle: &tauri::AppHandle) -> core::Result<()> {
    if let Some(settings_store) = app_handle.try_state::<settings::SettingsStore>() {
        if !settings_store.snapshot().onboarding.completed {
            return window::open_onboarding(app_handle);
        }
    }

    window::show_window(app_handle, window::PREFERENCE_WINDOW_LABEL)
}

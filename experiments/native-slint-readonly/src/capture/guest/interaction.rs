//! A separate native editor and one Slint window in the same disposable guest.
use super::{
    display, first_draw, ingest, millis, signal_page, CapturePanel, ClipboardItemQuery, Listener,
    Profile, Result, Sample,
};
use crate::{
    capture::selection, guest_clipboard::transfer, guest_editor::GuestEditor,
    guest_formats::Format, guest_hotkey::GuestHotkey, reader, Runtime,
};
use serde_json::json;
use slint::{
    platform::{PointerEventButton, WindowEvent},
    winit_030::{
        winit::raw_window_handle::{HasWindowHandle, RawWindowHandle},
        WinitWindowAccessor,
    },
    ComponentHandle, LogicalPosition, Model, Timer,
};
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::{
    env, fs,
    io::Write,
    path::PathBuf,
    process::Command,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::HWND,
    UI::{
        Input::KeyboardAndMouse::GetFocus,
        WindowsAndMessaging::{
            GetAncestor, GetForegroundWindow, IsWindowVisible, SetForegroundWindow, GA_ROOT,
        },
    },
};

pub(super) mod resident;

fn runtime() -> Result<Runtime> {
    Ok(tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()?)
}

fn backend() -> Result<()> {
    slint::BackendSelector::new()
        .backend_name("winit".into())
        .renderer_name("software".into())
        .select()?;
    Ok(())
}

// The writer is closed before the parent starts any child. Existing-history
// timing includes setup from main, not the time to manufacture the fixture.
pub(crate) fn existing(started: Instant) -> Result<()> {
    reader::require_guest()?;
    let runner = PathBuf::from(env::var_os("RUNNER_TEMP").ok_or("missing guest root")?);
    let file = selection::existing_file(&runner, &env::current_dir()?)?;
    let rt = runtime()?;
    backend()?;
    for round in 0..3 {
        let start = if round == 0 { started } else { Instant::now() };
        let pool = rt.block_on(
            SqlitePoolOptions::new().max_connections(1).connect_with(
                SqliteConnectOptions::new()
                    .filename(&file)
                    .read_only(true)
                    .create_if_missing(false),
            ),
        )?;
        let listener = Listener::start()?;
        let ready = millis(start);
        let page = rt.block_on(reader::page(&pool, &ClipboardItemQuery::default()))?;
        if page.total != 10000
            || page.rows.len() != 20
            || page.rows.iter().any(|r| !r.id.starts_with("fixture-"))
        {
            return Err("existing fixture mismatch".into());
        }
        let panel = CapturePanel::new()?;
        display(&panel, page);
        panel.set_status("10,000 existing items".into());
        first_draw(&panel)?;
        let frame = millis(start);
        panel.hide()?;
        drop(panel);
        listener.stop()?;
        rt.block_on(pool.close());
        println!(
            "M2_EXISTING {}",
            json!({"round":round,"readyMs":ready,"firstFrameMs":frame})
        );
    }
    Ok(())
}

fn measure_existing(profile: &Profile) -> Result<()> {
    let before = fs::read(profile.path())?;
    for _ in 0..5 {
        let child = Command::new(env::current_exe()?)
            .arg("--guest-existing")
            .current_dir(profile.0.path())
            .output()?;
        if !child.status.success() {
            return Err("existing fixture child failed".into());
        }
        let output = std::str::from_utf8(&child.stdout)?;
        for line in output.lines().filter(|s| s.starts_with("M2_EXISTING ")) {
            println!("{line}");
        }
        if fs::read(profile.path())? != before {
            return Err("existing fixture changed".into());
        }
    }
    Ok(())
}

fn panel_handle(panel: &CapturePanel) -> Result<HWND> {
    let hwnd = panel
        .window()
        .with_winit_window(|w| match w.window_handle().ok()?.as_raw() {
            RawWindowHandle::Win32(handle) => Some(handle.hwnd.get() as HWND),
            _ => None,
        })
        .flatten()
        .ok_or("missing Slint HWND")?;
    Ok(hwnd)
}

fn foreground_panel(panel: &CapturePanel) -> Result<HWND> {
    let hwnd = panel_handle(panel)?;
    unsafe {
        SetForegroundWindow(hwnd);
        if IsWindowVisible(hwnd) == 0
            || GetForegroundWindow() != hwnd
            || GetAncestor(GetFocus(), GA_ROOT) != hwnd
        {
            return Err("Slint activation failed".into());
        }
    }
    Ok(hwnd)
}

fn choose(panel: &CapturePanel, index: usize) -> Result<String> {
    let expected = panel
        .get_rows()
        .row_data(index)
        .ok_or("missing selection row")?
        .key;
    let position = LogicalPosition::new(74., panel.get_first_row_y() + 65. * index as f32);
    let button = PointerEventButton::Left;
    panel.set_current("".into());
    panel
        .window()
        .dispatch_event(WindowEvent::PointerPressed { position, button });
    panel
        .window()
        .dispatch_event(WindowEvent::PointerReleased { position, button });
    if expected.is_empty() || panel.get_current() != expected {
        return Err("Slint selection callback failed".into());
    }
    Ok(expected.to_string())
}

pub(crate) fn interact() -> Result<()> {
    reader::require_guest()?;
    let runner =
        PathBuf::from(env::var_os("RUNNER_TEMP").ok_or("missing guest root")?).canonicalize()?;
    let rt = runtime()?;
    let mut profile = rt.block_on(Profile::create(&runner))?;
    measure_existing(&profile)?;
    backend()?;
    let file = profile.0.path().join("Paste3000 sample 文件.txt");
    fs::File::create_new(&file)?.write_all(b"Paste3000 disposable fixture")?;
    let session = rt.block_on(profile.open())?;
    let pool = &session.pool;
    let listener = Listener::start()?;
    let panel = CapturePanel::new()?;
    let weak = panel.as_weak();
    panel.on_choose(move |key| {
        if let Some(p) = weak.upgrade() {
            p.set_current(key)
        }
    });
    for (key, sample) in [("m2-a", Sample::Alpha), ("m2-unicode", Sample::Unicode)] {
        let text = listener.capture(sample)?;
        let mut event = None;
        rt.block_on(ingest(pool, key, &text, |e| event = Some(e)))?;
        if !event.is_some_and(|e| e.id == key && !e.deduplicated) {
            return Err("selection ingest failed".into());
        }
        display(&panel, rt.block_on(signal_page(pool))?);
    }
    if panel.get_rows().row_count() != 2 {
        return Err("missing captured selections".into());
    }
    panel.set_status("Choose a captured item".into());
    panel.set_activity("Ctrl + Shift + F8    /    Restore editor".into());
    first_draw(&panel)?;
    let mut hwnd = foreground_panel(&panel)?;
    panel.hide()?;
    let editor = GuestEditor::create()?;
    editor.activate()?;
    let ime_context = editor.ime_available();
    let hotkey = GuestHotkey::register()?;
    let mut wake = Vec::new();
    let mut paste = Vec::new();
    let mut unicode = 0;
    for i in 0..30 {
        if unsafe { IsWindowVisible(hwnd) } != 0 || !editor.is_focused() {
            return Err("unexpected pre-activation state".into());
        }
        panel.set_session(format!("Cycle {} / 30", i + 1).into());
        let start = Instant::now();
        hotkey.trigger(editor.hwnd())?;
        first_draw(&panel)?;
        hwnd = foreground_panel(&panel)?;
        wake.push(millis(start));
        let selected_at = Instant::now();
        let key = choose(&panel, i % 2)?;
        let text = rt.block_on(selection::resolve(pool, &key))?;
        unicode += usize::from(key == "m2-unicode");
        if i == 0 && transfer::selected(&editor, &text).is_ok() {
            return Err("unfocused write accepted".into());
        }
        panel.hide()?;
        editor.activate()?;
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            return Err("Slint panel did not hide".into());
        }
        let seq = transfer::selected(&editor, &text)?;
        if i == 0 {
            if editor.paste_text(&text, seq.wrapping_add(1)).is_ok() {
                return Err("stale sequence accepted".into());
            }
            editor.probe_composition(&text, seq)?;
        }
        editor.paste_text(&text, seq)?;
        paste.push(millis(selected_at));
    }
    hotkey.close()?;
    GuestHotkey::register()?.close()?;
    if unicode != 15 {
        return Err("unexpected Unicode cycle count".into());
    }
    for format in [Format::Html, Format::Rtf, Format::Image, Format::File] {
        transfer::deliver(&editor, format, &file)?;
    }
    let text = rt.block_on(selection::resolve(pool, "m2-unicode"))?;
    editor.paste_text(&text, transfer::selected(&editor, &text)?)?;
    listener.stop()?;
    let count: i64 =
        rt.block_on(sqlx::query_scalar("SELECT COUNT(*) FROM clipboard_items").fetch_one(pool))?;
    let usages: i64 = rt.block_on(
        sqlx::query_scalar(
            "SELECT SUM(use_count) FROM clipboard_items WHERE id IN ('m2-a','m2-unicode')",
        )
        .fetch_one(pool),
    )?;
    if count != 10002 || usages != 2 {
        return Err("writeback recaptured".into());
    }
    rt.block_on(session.close());
    drop(panel);
    println!(
        "M2_INTERACTION {}",
        json!({"wakeMs":wake,"pasteMs":paste,"unicode":unicode,
        "imeContext":ime_context,"compositionBlocked":true,"staleBlocked":true,"focusBlocked":true,
        "hotkeyReleased":true,"noRecapture":true,"html":true,"rtf":true,"dib":true,"hdrop":true,"fallbacks":2})
    );
    Timer::single_shot(Duration::from_millis(350), || {
        println!("M2_EDITOR_READY");
        std::io::stdout().flush().expect("flush marker");
    });
    Timer::single_shot(Duration::from_secs(8), || {
        slint::quit_event_loop().expect("finish editor screenshot")
    });
    slint::run_event_loop_until_quit()?;
    editor.close()?;
    profile.0.close()?;
    println!("M2_INTERACTION_PASS");
    Ok(())
}

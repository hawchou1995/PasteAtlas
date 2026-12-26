//! Resident mode. Only the keyboard worker requests activation. The test driver
//! injects the fixed chord, waits for a rendered frame and selects a visible row.
use super::*;
use crate::{
    guest_clipboard::resident::Resident,
    guest_editor::peer::Peer,
    guest_hotkey::{send_chord, NativeHotkey},
};
use slint::winit_030::{winit::event::WindowEvent as WinitEvent, EventResult};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

#[derive(Default)]
struct Flow {
    active: Cell<bool>,
}
impl Flow {
    fn observe(&self, event: &WinitEvent) {
        if matches!(event, WinitEvent::Focused(false)) {
            self.active.set(false);
        }
    }

    fn activate(&self, focused: bool) -> bool {
        focused && !self.active.replace(true)
    }

    fn choose(&self, focused: bool) -> bool {
        self.active.take() && focused
    }
}

struct Host {
    peer: Peer,
    clipboard: Resident,
    flow: Rc<Flow>,
    callbacks: usize,
    cancelled: usize,
    suppressed: usize,
}

impl Host {
    fn show(&mut self, panel: &CapturePanel) -> Result<()> {
        if !self.flow.activate(self.peer.target.focused()) {
            return Err("stale hotkey target".into());
        }
        panel.show()?;
        foreground_panel(panel)?;
        self.callbacks += 1;
        Ok(())
    }

    fn deliver(
        &mut self,
        panel: &CapturePanel,
        key: &str,
        pool: &sqlx::SqlitePool,
        rt: &Runtime,
    ) -> Result<()> {
        let hwnd = panel_handle(panel)?;
        let active = || unsafe {
            GetForegroundWindow() == hwnd
                && GetAncestor(GetFocus(), GA_ROOT) == hwnd
                && IsWindowVisible(hwnd) != 0
        };
        if !self.flow.choose(active()) {
            self.cancelled += 1;
            return Ok(());
        }
        let text = rt.block_on(selection::resolve(pool, key))?;
        if !active() {
            return Err("target changed during selection".into());
        }
        if self.suppressed == 0 && self.peer.target.paste((0, 0)).is_ok() {
            return Err("unfocused editor accepted".into());
        }
        // The foreground process grants the editor the right to reactivate before hiding.
        unsafe {
            windows_sys::Win32::UI::WindowsAndMessaging::AllowSetForegroundWindow(
                self.peer.target.pid,
            );
        }
        panel.hide()?;
        if unsafe { IsWindowVisible(hwnd) } != 0 {
            return Err("resident panel stayed visible".into());
        }
        self.peer.restore()?;
        self.peer.request("SELECT")?;
        if !self.peer.target.focused() {
            return Err("lost target before write".into());
        }
        let stamp = self.clipboard.writeback(&text)?;
        if self.suppressed == 0
            && self
                .peer
                .target
                .paste((stamp.0, stamp.1.wrapping_add(1)))
                .is_ok()
        {
            return Err("stale clipboard accepted".into());
        }
        self.peer.target.paste(stamp)?;
        self.peer
            .request(if key == "m2-a" { "CHECK_A" } else { "CHECK_U" })?;
        self.suppressed += 1;
        Ok(())
    }

    fn copy(
        &mut self,
        rt: &Runtime,
        pool: &sqlx::SqlitePool,
        sample: Sample,
        duplicate: bool,
    ) -> Result<()> {
        let (command, id) = match sample {
            Sample::Alpha => ("COPY_A", "m2-a"),
            Sample::Unicode => ("COPY_U", "m2-unicode"),
            _ => return Err("unknown copy fixture".into()),
        };
        self.peer.request(command)?;
        let event = self.clipboard.copy()?;
        if event != sample {
            return Err("unexpected peer clipboard event".into());
        }
        let mut committed = None;
        rt.block_on(ingest(
            pool,
            if duplicate { "m2-repeat" } else { id },
            event.text(),
            |e| committed = Some(e),
        ))?;
        if !committed.is_some_and(|e| e.id == id && e.deduplicated == duplicate) {
            return Err("external capture mismatch".into());
        }
        Ok(())
    }
}

pub(crate) fn run() -> Result<()> {
    reader::require_guest()?;
    let runner =
        PathBuf::from(env::var_os("RUNNER_TEMP").ok_or("missing guest root")?).canonicalize()?;
    let rt = Rc::new(runtime()?);
    let mut profile = rt.block_on(Profile::create(&runner))?;
    let session = rt.block_on(profile.open())?;
    let pool = &session.pool;
    backend()?;
    let panel = CapturePanel::new()?;
    panel.set_status("Resident hotkey   /   Cross-process paste".into());
    panel.set_activity("Ctrl + Shift + F8    /    External editor".into());
    first_draw(&panel)?;
    foreground_panel(&panel)?;
    panel.hide()?;
    eprintln!("HOST_STAGE editor");
    let peer = Peer::start()?;
    let target = peer.target;
    let clipboard = Resident::start(target.root, target.pid)?;
    let mut host = Host {
        peer,
        clipboard,
        flow: Rc::default(),
        callbacks: 0,
        cancelled: 0,
        suppressed: 0,
    };
    eprintln!("HOST_STAGE capture");
    for sample in [Sample::Alpha, Sample::Unicode] {
        host.copy(&rt, pool, sample, false)?;
        display(&panel, rt.block_on(signal_page(pool))?);
    }
    if panel.get_rows().row_count() != 2 {
        return Err("unexpected resident row count".into());
    }
    let host = Rc::new(RefCell::new(host));
    let failure = Rc::new(RefCell::new(None));
    let rendered = Rc::new(Cell::new(false));
    let armed = Rc::new(Cell::new(false));
    {
        let (weak, state, err, armed) = (
            panel.as_weak(),
            Rc::downgrade(&host),
            failure.clone(),
            armed.clone(),
        );
        panel.on_wake(move || {
            if let (Some(p), Some(state)) = (weak.upgrade(), state.upgrade()) {
                match state.borrow_mut().show(&p) {
                    Ok(()) => {
                        armed.set(true);
                        p.window().request_redraw();
                    }
                    Err(e) => {
                        *err.borrow_mut() = Some(e);
                        let _ = slint::quit_event_loop();
                    }
                }
            }
        });
    }
    {
        let (weak, state, err, rt, pool) = (
            panel.as_weak(),
            Rc::downgrade(&host),
            failure.clone(),
            rt.clone(),
            pool.clone(),
        );
        panel.on_choose(move |key| {
            if let (Some(p), Some(state)) = (weak.upgrade(), state.upgrade()) {
                p.set_current(key.clone());
                if let Err(e) = state.borrow_mut().deliver(&p, key.as_str(), &pool, &rt) {
                    *err.borrow_mut() = Some(e);
                }
            }
        });
    }
    {
        let seen = rendered.clone();
        let flow = host.borrow().flow.clone();
        panel.window().on_winit_window_event(move |_, event| {
            flow.observe(event);
            if matches!(event, WinitEvent::RedrawRequested) && armed.replace(false) {
                seen.set(true);
                let _ = slint::quit_event_loop();
            }
            EventResult::Propagate
        });
    }
    let weak = panel.as_weak();
    let shortcut = NativeHotkey::start(move |hwnd, pid| {
        if (hwnd, pid) == (target.root, target.pid) {
            let _ = weak.upgrade_in_event_loop(|panel| panel.invoke_wake());
        }
    })?;
    let (mut wake, mut paste, mut unicode) = (Vec::new(), Vec::new(), 0);
    let mut last = Sample::Alpha;
    for round in 0..=30 {
        if !target.focused() || panel.window().is_visible() {
            return Err("unexpected resident focus".into());
        }
        if round == 30 {
            eprintln!("HOST_STAGE recopy");
            host.borrow_mut().copy(&rt, pool, last, true)?;
            panel.set_session("Cancel after focus loss".into());
        } else {
            panel.set_session(format!("Cycle {} / 30", round + 1).into());
        }
        rendered.set(false);
        let watchdog = Timer::default();
        watchdog.start(slint::TimerMode::SingleShot, Duration::from_secs(6), || {
            let _ = slint::quit_event_loop();
        });
        eprintln!("HOST_STAGE callback");
        let start = Instant::now();
        send_chord(target.root as HWND, target.pid)?;
        slint::run_event_loop_until_quit()?;
        watchdog.stop();
        if let Some(err) = failure.borrow_mut().take() {
            return Err(err);
        }
        if !rendered.get() || unsafe { GetForegroundWindow() } != panel_handle(&panel)? {
            return Err("missing resident redraw".into());
        }
        if round == 30 {
            eprintln!("HOST_STAGE cancellation");
            use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
            let sequence = unsafe { GetClipboardSequenceNumber() };
            let requests = host.borrow().peer.requests;
            let other = GuestEditor::create()?;
            other.activate()?;
            let pump = Timer::default();
            pump.start(
                slint::TimerMode::SingleShot,
                Duration::from_millis(250),
                || {
                    let _ = slint::quit_event_loop();
                },
            );
            slint::run_event_loop_until_quit()?;
            if !other.is_focused() || host.borrow().flow.active.get() {
                return Err("lost focus did not cancel selection".into());
            }
            let hwnd = foreground_panel(&panel)?;
            choose(&panel, 0)?;
            if failure.borrow().is_some()
                || host.borrow().cancelled != 1
                || host.borrow().peer.requests != requests
                || unsafe { GetForegroundWindow() } != hwnd
                || sequence == 0
                || unsafe { GetClipboardSequenceNumber() } != sequence
            {
                return Err("cancelled choice reached the editor".into());
            }
            other.close()?;
            panel.hide()?;
            break;
        }
        wake.push(millis(start));
        eprintln!("HOST_STAGE selection");
        let start = Instant::now();
        let key = choose(&panel, round % 2)?;
        if let Some(err) = failure.borrow_mut().take() {
            return Err(err);
        }
        if !target.focused() || host.borrow().suppressed != round + 1 {
            return Err("missing peer receipt".into());
        }
        paste.push(millis(start));
        last = if key == "m2-a" {
            Sample::Alpha
        } else {
            unicode += 1;
            Sample::Unicode
        };
    }
    shortcut.close()?;
    NativeHotkey::start(|_, _| {})?.close()?;
    drop(panel);
    let host = Rc::try_unwrap(host)
        .map_err(|_| "resident still referenced")?
        .into_inner();
    host.clipboard.stop()?;
    host.peer.close()?;
    let totals:(i64,i64)=rt.block_on(sqlx::query_as("SELECT COUNT(*), SUM(CASE WHEN id IN ('m2-a','m2-unicode') THEN use_count ELSE 0 END) FROM clipboard_items").fetch_one(pool))?;
    if totals != (10002, 3)
        || host.callbacks != 31
        || host.cancelled != 1
        || host.suppressed != 30
        || unicode != 15
    {
        return Err("resident counts incorrect".into());
    }
    rt.block_on(session.close());
    let reopened = rt.block_on(profile.open())?;
    for id in ["m2-a", "m2-unicode"] {
        rt.block_on(selection::resolve(&reopened.pool, id))?;
    }
    rt.block_on(reopened.close());
    profile.0.close()?;
    println!(
        "M2_HOST {}",
        json!({"wakeMs":wake,"pasteMs":paste,"unicode":unicode,"callbacks":host.callbacks,"cancelled":host.cancelled,"suppressed":host.suppressed,"rows":totals.0,"uses":totals.1,"reopened":true,"recopy":true,"released":true,"crossProcess":true})
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn returning_to_the_panel_does_not_revive_the_previous_target() {
        let flow = Flow::default();
        assert!(flow.activate(true));
        flow.observe(&WinitEvent::Focused(false));
        flow.observe(&WinitEvent::Focused(true));
        assert!(!flow.choose(true));
        assert!(flow.activate(true));
        flow.observe(&WinitEvent::RedrawRequested);
        assert!(flow.choose(true));
    }

    #[test]
    fn shortcut_and_selection_must_belong_to_one_focus_cycle() {
        let flow = Flow::default();
        assert!(!flow.choose(true));
        assert!(!flow.activate(false));
        assert!(flow.activate(true));
        assert!(!flow.activate(true));
        assert!(!flow.choose(false));
        assert!(!flow.choose(true));
        assert!(flow.activate(true));
        assert!(flow.choose(true));
        assert!(!flow.choose(true));
    }
}

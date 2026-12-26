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
    rc::{Rc, Weak},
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

const CYCLES: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Startup,
    Ready(usize),
    Wake(usize),
    Redraw(usize),
    PostRedraw(usize),
    Choosing(usize),
    SwitchFocus,
    CancelFocus,
    CancelReady,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WakeAction {
    Select { round: usize, row: usize },
    SwitchFocus,
}

/// Pure acceptance sequencer. Side effects run only after its phase checks pass.
struct Machine {
    phase: Phase,
    ready_ms: f64,
    wake: Vec<f64>,
    paste: Vec<f64>,
    unicode: usize,
    last: Sample,
    cancel_sequence: u32,
    cancel_requests: usize,
}

impl Machine {
    fn new() -> Self {
        Self {
            phase: Phase::Startup,
            ready_ms: 0.0,
            wake: Vec::with_capacity(CYCLES),
            paste: Vec::with_capacity(CYCLES),
            unicode: 0,
            last: Sample::Alpha,
            cancel_sequence: 0,
            cancel_requests: 0,
        }
    }

    fn require(&self, phase: Phase) -> Result<()> {
        if self.phase == phase {
            Ok(())
        } else {
            Err("resident phase mismatch".into())
        }
    }

    fn start_first(&mut self) -> Result<()> {
        self.require(Phase::Startup)?;
        self.phase = Phase::Ready(0);
        Ok(())
    }

    fn chord_sent(&mut self, round: usize, ready_ms: Option<f64>) -> Result<()> {
        self.require(Phase::Ready(round))?;
        if round == 0 {
            let ms = ready_ms.ok_or("missing ready measurement")?;
            if !ms.is_finite() || ms < 0.0 {
                return Err("invalid ready measurement".into());
            }
            self.ready_ms = ms;
        } else if ready_ms.is_some() {
            return Err("unexpected ready measurement".into());
        }
        self.phase = Phase::Wake(round);
        Ok(())
    }

    fn woke(&mut self) -> Result<usize> {
        let Phase::Wake(round) = self.phase else {
            return Err("unexpected resident wake".into());
        };
        self.phase = Phase::Redraw(round);
        Ok(round)
    }

    fn redrawn(&mut self) -> bool {
        if let Phase::Redraw(round) = self.phase {
            self.phase = Phase::PostRedraw(round);
            true
        } else {
            false
        }
    }

    fn wake_done(&mut self, wake_ms: f64, foreground: bool) -> Result<WakeAction> {
        let Phase::PostRedraw(round) = self.phase else {
            return Err("resident phase mismatch".into());
        };
        if !foreground || !wake_ms.is_finite() || wake_ms < 0.0 {
            return Err("missing resident redraw".into());
        }
        if round < CYCLES {
            self.wake.push(wake_ms);
            self.phase = Phase::Choosing(round);
            Ok(WakeAction::Select {
                round,
                row: round % 2,
            })
        } else {
            self.phase = Phase::SwitchFocus;
            Ok(WakeAction::SwitchFocus)
        }
    }

    fn chosen(
        &mut self,
        round: usize,
        key: &str,
        paste_ms: f64,
        focused: bool,
        suppressed: usize,
        failed: bool,
    ) -> Result<usize> {
        self.require(Phase::Choosing(round))?;
        if failed || !focused || suppressed != round + 1 || !paste_ms.is_finite() || paste_ms < 0.0
        {
            return Err("missing peer receipt".into());
        }
        self.paste.push(paste_ms);
        self.last = if key == "m2-a" {
            Sample::Alpha
        } else {
            self.unicode += 1;
            Sample::Unicode
        };
        self.phase = Phase::Ready(round + 1);
        Ok(round + 1)
    }

    fn begin_cancel(&mut self, sequence: u32, requests: usize) -> Result<()> {
        self.require(Phase::SwitchFocus)?;
        self.cancel_sequence = sequence;
        self.cancel_requests = requests;
        self.phase = Phase::CancelFocus;
        Ok(())
    }

    fn cancel_focus_ready(&mut self, other_focused: bool, flow_active: bool) -> Result<()> {
        self.require(Phase::CancelFocus)?;
        if !other_focused || flow_active {
            return Err("lost focus did not cancel selection".into());
        }
        self.phase = Phase::CancelReady;
        Ok(())
    }

    fn finish_cancel(
        &mut self,
        cancelled: usize,
        requests: usize,
        foreground: bool,
        sequence: u32,
        failed: bool,
    ) -> Result<()> {
        self.require(Phase::CancelReady)?;
        if failed
            || cancelled != 1
            || requests != self.cancel_requests
            || !foreground
            || self.cancel_sequence == 0
            || sequence != self.cancel_sequence
        {
            return Err("cancelled choice reached the editor".into());
        }
        self.phase = Phase::Done;
        Ok(())
    }

    fn verify(&self, loop_starts: usize) -> Result<()> {
        if loop_starts != 1
            || self.phase != Phase::Done
            || self.wake.len() != CYCLES
            || self.paste.len() != CYCLES
            || self.unicode != 15
            || !self.ready_ms.is_finite()
            || self.ready_ms < 0.0
        {
            return Err("resident loop evidence incorrect".into());
        }
        Ok(())
    }
}

struct Timers {
    watchdog: Timer,
}

/// Cloned into timer and window callbacks. Holds no strong Host or Machine ref.
#[derive(Clone)]
struct DriverCtx {
    panel: slint::Weak<CapturePanel>,
    host: Weak<RefCell<Host>>,
    machine: Weak<RefCell<Machine>>,
    timers: Weak<Timers>,
    other: Rc<RefCell<Option<GuestEditor>>>,
    failure: Rc<RefCell<Option<Box<dyn std::error::Error>>>>,
    wake_start: Rc<Cell<Instant>>,
    rt: Rc<Runtime>,
    pool: sqlx::SqlitePool,
    entered: Instant,
}

impl DriverCtx {
    fn fail(&self, error: Box<dyn std::error::Error>) {
        *self.failure.borrow_mut() = Some(error);
        let _ = slint::quit_event_loop();
    }

    /// Fresh single-shot slot each time: Slint removes a SingleShot slot after its
    /// callback returns, so reusing one Timer handle inside itself would drop it.
    fn schedule_step(&self, after: Duration) {
        let ctx = self.clone();
        Timer::single_shot(after, move || ctx.run_step());
    }

    fn arm_watchdog(&self, after: Duration) {
        if let Some(timers) = self.timers.upgrade() {
            let failure = self.failure.clone();
            timers
                .watchdog
                .start(slint::TimerMode::SingleShot, after, move || {
                    *failure.borrow_mut() = Some("resident stage timed out".into());
                    let _ = slint::quit_event_loop();
                });
        }
    }

    fn stop_watchdog(&self) {
        if let Some(timers) = self.timers.upgrade() {
            timers.watchdog.stop();
        }
    }

    fn run_step(&self) {
        if let Err(error) = self.step() {
            self.fail(error);
        }
    }

    fn send_round(
        &self,
        panel: &CapturePanel,
        host: &RefCell<Host>,
        machine: &RefCell<Machine>,
    ) -> Result<()> {
        let phase = machine.borrow().phase;
        let Phase::Ready(round) = phase else {
            return Err("resident round not ready".into());
        };
        let target = host.borrow().peer.target;
        if !target.focused() || panel.window().is_visible() {
            return Err("unexpected resident focus".into());
        }
        if round == CYCLES {
            eprintln!("HOST_STAGE recopy");
            let last = machine.borrow().last;
            host.borrow_mut().copy(&self.rt, &self.pool, last, true)?;
            panel.set_session("Cancel after focus loss".into());
        } else {
            panel.set_session(format!("Cycle {} / 30", round + 1).into());
        }
        self.arm_watchdog(Duration::from_secs(6));
        eprintln!("HOST_STAGE callback");
        let start = Instant::now();
        self.wake_start.set(start);
        machine
            .borrow_mut()
            .chord_sent(round, (round == 0).then(|| millis(self.entered)))?;
        send_chord(target.root as HWND, target.pid)?;
        Ok(())
    }

    fn step(&self) -> Result<()> {
        use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
        let panel = self.panel.upgrade().ok_or("resident panel dropped")?;
        let host = self.host.upgrade().ok_or("resident host dropped")?;
        let machine = self.machine.upgrade().ok_or("resident machine dropped")?;
        let phase = machine.borrow().phase;
        match phase {
            Phase::Startup => {
                if panel_handle(&panel).is_err() {
                    self.schedule_step(Duration::from_millis(10));
                } else {
                    machine.borrow_mut().start_first()?;
                    self.send_round(&panel, &host, &machine)?;
                }
            }
            Phase::PostRedraw(_) => {
                self.stop_watchdog();
                let foreground = unsafe { GetForegroundWindow() } == panel_handle(&panel)?;
                let action = machine
                    .borrow_mut()
                    .wake_done(millis(self.wake_start.get()), foreground)?;
                match action {
                    WakeAction::Select { round, row } => {
                        eprintln!("HOST_STAGE selection");
                        let start = Instant::now();
                        let key = choose(&panel, row)?;
                        if let Some(err) = self.failure.borrow_mut().take() {
                            return Err(err);
                        }
                        let target = host.borrow().peer.target;
                        let focused = target.focused();
                        let suppressed = host.borrow().suppressed;
                        let paste_ms = millis(start);
                        machine
                            .borrow_mut()
                            .chosen(round, &key, paste_ms, focused, suppressed, false)?;
                        self.send_round(&panel, &host, &machine)?;
                    }
                    WakeAction::SwitchFocus => {
                        eprintln!("HOST_STAGE cancellation");
                        let sequence = unsafe { GetClipboardSequenceNumber() };
                        let requests = host.borrow().peer.requests;
                        machine.borrow_mut().begin_cancel(sequence, requests)?;
                        let other = GuestEditor::create()?;
                        other.activate()?;
                        *self.other.borrow_mut() = Some(other);
                        self.arm_watchdog(Duration::from_secs(6));
                        self.schedule_step(Duration::from_millis(250));
                    }
                }
            }
            Phase::CancelFocus => {
                let other_focused = self
                    .other
                    .borrow()
                    .as_ref()
                    .is_some_and(|other| other.is_focused());
                let flow_active = host.borrow().flow.active.get();
                machine
                    .borrow_mut()
                    .cancel_focus_ready(other_focused, flow_active)?;
                let hwnd = foreground_panel(&panel)?;
                choose(&panel, 0)?;
                if let Some(err) = self.failure.borrow_mut().take() {
                    return Err(err);
                }
                let (cancelled, requests) = {
                    let h = host.borrow();
                    (h.cancelled, h.peer.requests)
                };
                let sequence = unsafe { GetClipboardSequenceNumber() };
                machine.borrow_mut().finish_cancel(
                    cancelled,
                    requests,
                    unsafe { GetForegroundWindow() } == hwnd,
                    sequence,
                    false,
                )?;
                let other = self
                    .other
                    .borrow_mut()
                    .take()
                    .ok_or("missing cancellation editor")?;
                other.close()?;
                panel.hide()?;
                self.stop_watchdog();
                let _ = slint::quit_event_loop();
            }
            _ => return Err("unexpected resident step".into()),
        }
        Ok(())
    }
}

pub(crate) fn run() -> Result<()> {
    let entered = Instant::now();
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
    let machine = Rc::new(RefCell::new(Machine::new()));
    let timers = Rc::new(Timers {
        watchdog: Timer::default(),
    });
    let failure: Rc<RefCell<Option<Box<dyn std::error::Error>>>> = Rc::new(RefCell::new(None));
    let ctx = DriverCtx {
        panel: panel.as_weak(),
        host: Rc::downgrade(&host),
        machine: Rc::downgrade(&machine),
        timers: Rc::downgrade(&timers),
        other: Rc::new(RefCell::new(None)),
        failure: failure.clone(),
        wake_start: Rc::new(Cell::new(entered)),
        rt: rt.clone(),
        pool: pool.clone(),
        entered,
    };
    {
        let (weak, state, err, machine) = (
            panel.as_weak(),
            Rc::downgrade(&host),
            failure.clone(),
            Rc::downgrade(&machine),
        );
        panel.on_wake(move || {
            let (Some(p), Some(state), Some(machine)) =
                (weak.upgrade(), state.upgrade(), machine.upgrade())
            else {
                return;
            };
            let woke = machine.borrow_mut().woke();
            if let Err(e) = woke {
                *err.borrow_mut() = Some(e);
                let _ = slint::quit_event_loop();
                return;
            }
            let shown = state.borrow_mut().show(&p);
            match shown {
                Ok(()) => p.window().request_redraw(),
                Err(e) => {
                    *err.borrow_mut() = Some(e);
                    let _ = slint::quit_event_loop();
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
                    let _ = slint::quit_event_loop();
                }
            }
        });
    }
    {
        let flow = host.borrow().flow.clone();
        let hook_ctx = ctx.clone();
        panel.window().on_winit_window_event(move |_, event| {
            flow.observe(event);
            if matches!(event, WinitEvent::RedrawRequested) {
                let queued = hook_ctx
                    .machine
                    .upgrade()
                    .is_some_and(|m| m.borrow_mut().redrawn());
                if queued {
                    hook_ctx.schedule_step(Duration::ZERO);
                }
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
    ctx.schedule_step(Duration::from_millis(10));
    ctx.arm_watchdog(Duration::from_secs(6));
    let mut loop_starts = 0usize;
    loop_starts += 1;
    let loop_result = slint::run_event_loop_until_quit();
    timers.watchdog.stop();
    drop(timers);
    drop(ctx);
    loop_result?;
    if let Some(err) = failure.borrow_mut().take() {
        return Err(err);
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
    machine.borrow().verify(loop_starts)?;
    if totals != (10002, 3) || host.callbacks != 31 || host.cancelled != 1 || host.suppressed != 30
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
    let (wake, paste, unicode, ready_ms) = {
        let m = machine.borrow();
        (m.wake.clone(), m.paste.clone(), m.unicode, m.ready_ms)
    };
    println!(
        "M2_HOST {}",
        json!({"wakeMs":wake,"pasteMs":paste,"loopStarts":loop_starts,"readyMs":ready_ms,"unicode":unicode,"callbacks":host.callbacks,"cancelled":host.cancelled,"suppressed":host.suppressed,"rows":totals.0,"uses":totals.1,"reopened":true,"recopy":true,"released":true,"crossProcess":true})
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

    #[test]
    fn resident_uses_one_continuous_loop_without_predraw() {
        let source = include_str!("resident.rs");
        let production = source.split("#[cfg(test)]").next().unwrap();
        assert_eq!(
            production
                .matches("slint::run_event_loop_until_quit()")
                .count(),
            1,
            "resident acceptance must enter one continuous Slint event loop"
        );
        assert!(
            !production.contains("first_draw("),
            "first hotkey must not follow a pre-drawn warm-up frame"
        );
    }

    fn cancel_machine(sequence: u32, requests: usize) -> Result<Machine> {
        let mut m = Machine::new();
        m.start_first()?;
        for round in 0..CYCLES {
            m.chord_sent(round, if round == 0 { Some(12.5) } else { None })?;
            assert_eq!(m.woke()?, round);
            assert!(m.redrawn());
            let WakeAction::Select { round: r, row } = m.wake_done(3.5, true)? else {
                return Err("expected paste cycle".into());
            };
            assert_eq!((r, row), (round, round % 2));
            let key = if row == 0 { "m2-a" } else { "m2-unicode" };
            assert_eq!(
                m.chosen(round, key, 2.5, true, round + 1, false)?,
                round + 1
            );
        }
        m.chord_sent(CYCLES, None)?;
        assert_eq!(m.woke()?, CYCLES);
        assert!(m.redrawn());
        assert_eq!(m.wake_done(5.25, true)?, WakeAction::SwitchFocus);
        m.begin_cancel(sequence, requests)?;
        Ok(m)
    }

    #[test]
    fn first_hotkey_requires_measured_ready_and_real_wake_cycle() -> Result<()> {
        let mut m = Machine::new();
        assert_eq!(m.phase, Phase::Startup);
        assert!(!m.redrawn());
        assert!(m.woke().is_err());
        assert!(m.wake_done(5.0, true).is_err());
        m.start_first()?;
        assert_eq!(m.phase, Phase::Ready(0));
        assert!(m.start_first().is_err());
        assert!(m.chord_sent(0, None).is_err());
        assert!(m.chord_sent(0, Some(f64::NAN)).is_err());
        assert_eq!(m.phase, Phase::Ready(0));
        m.chord_sent(0, Some(12.5))?;
        assert_eq!(m.ready_ms, 12.5);
        assert!(m.wake.is_empty());
        assert!(!m.redrawn(), "stray redraw before hotkey must not advance");
        assert_eq!(m.woke()?, 0);
        assert!(
            m.woke().is_err(),
            "duplicate wake callback must be rejected"
        );
        assert!(m.redrawn());
        assert!(!m.redrawn());
        Ok(())
    }

    fn ready_choice() -> Result<Machine> {
        let mut m = Machine::new();
        m.start_first()?;
        m.chord_sent(0, Some(12.5))?;
        m.woke()?;
        assert!(m.redrawn());
        Ok(m)
    }

    #[test]
    fn wake_requires_foreground_panel_and_suppressed_peer_receipt() -> Result<()> {
        let mut m = ready_choice()?;
        assert!(m.wake_done(5.0, false).is_err());
        assert!(m.wake.is_empty());
        assert_eq!(m.phase, Phase::PostRedraw(0));
        assert_eq!(
            m.wake_done(5.0, true)?,
            WakeAction::Select { round: 0, row: 0 }
        );
        assert_eq!(m.phase, Phase::Choosing(0));
        assert!(m.chosen(0, "m2-a", 3.0, true, 0, false).is_err());
        assert!(m.chosen(0, "m2-a", 3.0, false, 1, false).is_err());
        assert!(m.chosen(0, "m2-a", 3.0, true, 1, true).is_err());
        assert!(m.paste.is_empty());
        assert_eq!(m.phase, Phase::Choosing(0));
        assert_eq!(m.chosen(0, "m2-unicode", 3.0, true, 1, false)?, 1);
        assert_eq!(m.phase, Phase::Ready(1));
        assert_eq!(m.unicode, 1);
        assert_eq!(m.last, Sample::Unicode);
        assert_eq!((m.wake[0], m.paste[0]), (5.0, 3.0));
        Ok(())
    }

    #[test]
    fn thirty_pastes_and_thirty_first_cancellation_complete_in_order() -> Result<()> {
        let m = cancel_machine(88, 50)?;
        assert_eq!(m.ready_ms, 12.5);
        assert_eq!(m.wake, vec![3.5; CYCLES]);
        assert_eq!(m.paste, vec![2.5; CYCLES]);
        assert_eq!(m.unicode, 15);
        Ok(())
    }

    #[test]
    fn cancellation_requires_verified_focus_and_unchanged_sequence() -> Result<()> {
        let mut m = cancel_machine(88, 50)?;
        assert!(m.finish_cancel(1, 50, true, 88, false).is_err());
        assert!(m.cancel_focus_ready(false, false).is_err());
        assert!(m.cancel_focus_ready(true, true).is_err());
        assert_eq!(m.phase, Phase::CancelFocus);
        m.cancel_focus_ready(true, false)?;
        assert_eq!(m.phase, Phase::CancelReady);
        for (cancelled, requests, foreground, sequence, failed) in [
            (0, 50, true, 88, false),
            (2, 50, true, 88, false),
            (1, 51, true, 88, false),
            (1, 50, false, 88, false),
            (1, 50, true, 89, false),
            (1, 50, true, 88, true),
        ] {
            assert!(m
                .finish_cancel(cancelled, requests, foreground, sequence, failed)
                .is_err());
            assert_eq!(m.phase, Phase::CancelReady);
        }
        m.finish_cancel(1, 50, true, 88, false)?;
        assert_eq!(m.phase, Phase::Done);
        assert!(m.finish_cancel(1, 50, true, 88, false).is_err());
        m.verify(1)?;
        for starts in [0, 2, 31] {
            assert!(m.verify(starts).is_err(), "loopStarts={starts} rejected");
        }
        let mut zero = cancel_machine(0, 50)?;
        zero.cancel_focus_ready(true, false)?;
        assert!(zero.finish_cancel(1, 50, true, 0, false).is_err());
        Ok(())
    }
}

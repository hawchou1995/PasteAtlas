//! Controlled interaction experiment for the GitHub-hosted Windows guest.
//! Only a test editor with the exact passed HWND and PID may receive test text.
use super::{event, foreground, Panel};
use clipboard_rs::{Clipboard, ClipboardContext};
use global_hotkey::{hotkey::{Code, HotKey, Modifiers}, GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};
use slint::{ComponentHandle, Model, Timer, TimerMode};
use slint::winit_030::WinitWindowAccessor;
use std::{cell::Cell, rc::Rc, time::{Duration, Instant}};
use windows_sys::Win32::UI::{Input::KeyboardAndMouse::{keybd_event, KEYEVENTF_KEYUP, VK_CONTROL}, WindowsAndMessaging::{GetWindowThreadProcessId, IsWindow, SetForegroundWindow}};

fn valid_target(id: usize, pid: u32) -> bool {
    let hwnd = id as _;
    let mut owner = 0;
    unsafe { IsWindow(hwnd) != 0 && GetWindowThreadProcessId(hwnd, &mut owner) != 0 && owner == pid }
}
fn paste_fixture(wnd: usize, pid: u32, text: String) -> Result<(), Box<dyn std::error::Error>> {
    if !valid_target(wnd, pid) || foreground() != wnd {
        return Err("fixture editor is not the foreground window".into());
    }
    if !text.starts_with("Fixture 09999 / ") {
        return Err("only the deterministic lab fixture is allowed".into());
    }
    ClipboardContext::new().map_err(|e| std::io::Error::other(e.to_string()))?.set_text(text).map_err(|e| std::io::Error::other(e.to_string()))?;
    if !valid_target(wnd, pid) || foreground() != wnd {
        return Err("focus changed before paste".into());
    }
    unsafe {
        keybd_event(VK_CONTROL as u8, 0, 0, 0);
        keybd_event(b'V', 0, 0, 0);
        keybd_event(b'V', 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_CONTROL as u8, 0, KEYEVENTF_KEYUP, 0);
    }
    Ok(())
}

pub(super) fn run(panel: Panel, start: Instant, target: usize, pid: u32) -> Result<(), Box<dyn std::error::Error>> {
    if !valid_target(target, pid) { return Err("invalid synthetic editor target".into()); }
    let manager = GlobalHotKeyManager::new()?;
    let hotkey = HotKey::new(Some(Modifiers::CONTROL | Modifiers::SHIFT), Code::F12);
    manager.register(hotkey)?;
    let fired = Rc::new(Cell::new(false));
    let timer = Timer::default();
    let weak = panel.as_weak();
    let observed = Rc::clone(&fired);
    timer.start(TimerMode::Repeated, Duration::from_millis(10), move || {
        while let Ok(h) = GlobalHotKeyEvent::receiver().try_recv() {
            if h.id != hotkey.id() || h.state != HotKeyState::Released || observed.replace(true) { continue; }
            let p = weak.upgrade().expect("panel");
            assert!(valid_target(target, pid) && foreground() == target, "fixture must be foreground before hotkey");
            event(start, "hotkey_received", "");
            let begin = Instant::now();
            p.show().expect("show on hotkey");
            Timer::single_shot(Duration::from_millis(100), move || {
                assert!(p.window().is_visible());
                assert_eq!(foreground(), target, "show stole target focus");
                event(start, "hotkey_open", &format!(",\"showAndSampleMs\":{},\"targetPreserved\":true",begin.elapsed().as_millis()));
                p.invoke_search("Fixture 09999".into());
                let model = p.get_rows();
                assert_eq!(model.row_count(),1);
                p.invoke_choose(model.row_data(0).expect("fixture"));
                let selected = p.get_selected().to_string();
                p.hide().expect("hide before paste");
                Timer::single_shot(Duration::from_millis(150), move || {
                    paste_fixture(target,pid,selected).expect("paste synthetic fixture into verified editor");
                    event(start, "paste_sent", ",\"targetPreserved\":true");
                    // Separate explicit edit/focus round; no paste in this round.
                    p.show().expect("show for explicit editing");
                    Timer::single_shot(Duration::from_millis(100), move || {
                        let focused = p.window().with_winit_window(|w| w.focus_window()).is_some();
                        assert!(focused, "native window missing");
                        Timer::single_shot(Duration::from_millis(250), move || {
                            let active = foreground();
                            let mut owner = 0;
                            unsafe { GetWindowThreadProcessId(active as _, &mut owner); }
                            let activated = active != target && owner == std::process::id();
                            if activated && valid_target(target,pid) {
                                unsafe { SetForegroundWindow(target as _); }
                            }
                            p.hide().expect("hide after editing");
                            Timer::single_shot(Duration::from_millis(150), move || {
                                event(start, "edit_focus_restore", &format!(",\"explicitActivation\":{},\"targetRestored\":{}",activated,foreground()==target));
                                slint::quit_event_loop().expect("quit");
                            });
                        });
                    });
                });
            });
        }
    });
    Timer::single_shot(Duration::ZERO, move || event(start, "focus_ready", ""));
    Timer::single_shot(Duration::from_secs(25), move || {
        event(start, "focus_timeout", "");
        slint::quit_event_loop().expect("quit");
    });
    slint::run_event_loop_until_quit()?;
    manager.unregister(hotkey)?;
    if !fired.get() { return Err("fixture hotkey was not received".into()); }
    Ok(())
}

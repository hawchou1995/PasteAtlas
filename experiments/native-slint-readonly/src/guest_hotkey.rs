//! Guest-only synthetic global hotkey lab. It registers exactly one fixed
//! chord, injects only that chord, and accepts only the matching thread
//! `WM_HOTKEY`. It installs no hooks and never observes or simulates any
//! other key.

use std::{
    error::Error,
    panic::{catch_unwind, AssertUnwindSafe},
    ptr,
    sync::mpsc,
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, HWND},
    System::Threading::{GetCurrentProcessId, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::{
            RegisterHotKey, SendInput, UnregisterHotKey, HOT_KEY_MODIFIERS, INPUT, INPUT_0,
            INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP, MOD_CONTROL,
            MOD_NOREPEAT, MOD_SHIFT, VK_CONTROL, VK_F8, VK_SHIFT,
        },
        WindowsAndMessaging::{
            GetAncestor, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, PeekMessageW,
            PostThreadMessageW, GA_ROOT, MSG, PM_NOREMOVE, PM_REMOVE, WM_HOTKEY, WM_QUIT,
        },
    },
};

const HOTKEY_ID: i32 = 0x5041;
const REGISTER_MODIFIERS: HOT_KEY_MODIFIERS = MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT;
const MESSAGE_MODIFIERS: u32 = MOD_CONTROL | MOD_SHIFT;
const HOTKEY_VK: u32 = VK_F8 as u32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct KeyStroke {
    vk: u16,
    up: bool,
}

const CHORD: [KeyStroke; 6] = [
    KeyStroke {
        vk: VK_CONTROL,
        up: false,
    },
    KeyStroke {
        vk: VK_SHIFT,
        up: false,
    },
    KeyStroke {
        vk: VK_F8,
        up: false,
    },
    KeyStroke {
        vk: VK_F8,
        up: true,
    },
    KeyStroke {
        vk: VK_SHIFT,
        up: true,
    },
    KeyStroke {
        vk: VK_CONTROL,
        up: true,
    },
];

const RELEASE_CHORD: [KeyStroke; 3] = [
    KeyStroke {
        vk: VK_F8,
        up: true,
    },
    KeyStroke {
        vk: VK_SHIFT,
        up: true,
    },
    KeyStroke {
        vk: VK_CONTROL,
        up: true,
    },
];

fn editor_is_eligible(
    non_null: bool,
    foreground_matches: bool,
    own_top_level: bool,
    same_thread: bool,
) -> bool {
    non_null && foreground_matches && own_top_level && same_thread
}

fn same_registration_thread(registered: u32, current: u32) -> bool {
    registered != 0 && registered == current
}

fn hotkey_message_matches(
    message: u32,
    wparam: usize,
    lparam: isize,
    id: i32,
    modifiers: u32,
    vk: u32,
) -> bool {
    if message != WM_HOTKEY || wparam != id as usize {
        return false;
    }
    let lparam = lparam as u32;
    (lparam & 0xFFFF) == modifiers && (lparam >> 16) == vk
}

fn foreground_hotkey_target(foreground: usize, root: usize, pid: u32) -> Option<(usize, u32)> {
    (foreground != 0 && root != 0 && pid != 0).then_some((root, pid))
}

fn chord_target_matches(
    pid: u32,
    hwnd_root: usize,
    foreground_root: usize,
    foreground_pid: u32,
) -> bool {
    pid != 0
        && hwnd_root != 0
        && foreground_root != 0
        && hwnd_root == foreground_root
        && foreground_pid == pid
}

fn inject_chord() -> Result<(), Box<dyn Error>> {
    let inputs = key_inputs(&CHORD);
    let sent = unsafe {
        SendInput(
            inputs.len() as u32,
            inputs.as_ptr(),
            std::mem::size_of::<INPUT>() as i32,
        )
    };
    if sent != inputs.len() as u32 {
        let code = unsafe { GetLastError() };
        if sent > 0 {
            let release = key_inputs(&RELEASE_CHORD);
            unsafe {
                SendInput(
                    release.len() as u32,
                    release.as_ptr(),
                    std::mem::size_of::<INPUT>() as i32,
                );
            }
        }
        return Err(format!(
            "SendInput injected {sent}/{} fixed hotkey events: {code}",
            inputs.len()
        )
        .into());
    }
    Ok(())
}

fn stroke_flags(up: bool) -> KEYBD_EVENT_FLAGS {
    if up {
        KEYEVENTF_KEYUP
    } else {
        0
    }
}

fn key_inputs(strokes: &[KeyStroke]) -> Vec<INPUT> {
    strokes
        .iter()
        .map(|stroke| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: stroke.vk,
                    wScan: 0,
                    dwFlags: stroke_flags(stroke.up),
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        })
        .collect()
}

const WAIT_LIMIT: Duration = Duration::from_secs(2);
const WAIT_STEP: Duration = Duration::from_millis(5);

/// Fixed synthetic hotkey registration; construct only through [`GuestHotkey::register`].
pub(crate) struct GuestHotkey {
    active: bool,
    thread_id: u32,
}

impl GuestHotkey {
    pub fn register() -> Result<Self, Box<dyn Error>> {
        crate::reader::require_guest()?;
        if unsafe { RegisterHotKey(ptr::null_mut(), HOTKEY_ID, REGISTER_MODIFIERS, HOTKEY_VK) } == 0
        {
            return Err(format!("RegisterHotKey failed: {}", unsafe { GetLastError() }).into());
        }
        Ok(Self {
            active: true,
            thread_id: unsafe { GetCurrentThreadId() },
        })
    }

    pub fn trigger(&self, editor: HWND) -> Result<(), Box<dyn Error>> {
        crate::reader::require_guest()?;

        let same_thread = same_registration_thread(self.thread_id, unsafe { GetCurrentThreadId() });
        let eligible = if editor.is_null() {
            false
        } else {
            let foreground = unsafe { GetForegroundWindow() };
            let root = unsafe { GetAncestor(editor, GA_ROOT) };
            let mut pid = 0u32;
            let owner_thread = unsafe { GetWindowThreadProcessId(editor, &mut pid) };
            let own_process = pid == unsafe { GetCurrentProcessId() };
            editor_is_eligible(
                true,
                foreground == editor,
                root == editor && own_process,
                same_thread && owner_thread == self.thread_id,
            )
        };
        if !eligible {
            return Err("hotkey trigger refused: editor is not the foreground owned top-level window on the registration thread".into());
        }

        let mut stale: MSG = unsafe { std::mem::zeroed() };
        if unsafe {
            PeekMessageW(
                &mut stale,
                ptr::null_mut(),
                WM_HOTKEY,
                WM_HOTKEY,
                PM_NOREMOVE,
            )
        } != 0
        {
            return Err("stale WM_HOTKEY before trigger".into());
        }

        inject_chord()?;

        wait_for_hotkey()
    }

    pub fn close(mut self) -> Result<(), Box<dyn Error>> {
        self.unregister()
    }

    fn unregister(&mut self) -> Result<(), Box<dyn Error>> {
        if !self.active {
            return Ok(());
        }
        if unsafe { UnregisterHotKey(ptr::null_mut(), HOTKEY_ID) } == 0 {
            return Err(format!("UnregisterHotKey failed: {}", unsafe { GetLastError() }).into());
        }
        self.active = false;
        Ok(())
    }
}

impl Drop for GuestHotkey {
    fn drop(&mut self) {
        let _ = self.unregister();
    }
}

/// Resident fixed hotkey; construct only through [`NativeHotkey::start`].
pub(crate) struct NativeHotkey {
    thread_id: u32,
    handle: Option<JoinHandle<Result<(), String>>>,
}

impl NativeHotkey {
    pub fn start(callback: impl Fn(usize, u32) + Send + 'static) -> Result<Self, Box<dyn Error>> {
        crate::reader::require_guest()?;
        let (ready_tx, ready_rx) = mpsc::channel();
        let handle = thread::Builder::new()
            .name("paste3000-native-hotkey".into())
            .spawn(move || hotkey_loop(callback, ready_tx))?;
        match ready_rx.recv() {
            Ok(Ok(thread_id)) => Ok(Self {
                thread_id,
                handle: Some(handle),
            }),
            Ok(Err(message)) => {
                let _ = handle.join();
                Err(message.into())
            }
            Err(_) => {
                let _ = handle.join();
                Err("native hotkey thread exited before reporting readiness".into())
            }
        }
    }

    pub fn close(mut self) -> Result<(), Box<dyn Error>> {
        self.shutdown()
    }

    fn shutdown(&mut self) -> Result<(), Box<dyn Error>> {
        crate::reader::require_guest()?;
        let Some(handle) = self.handle.take() else {
            return Ok(());
        };
        let thread_id = std::mem::replace(&mut self.thread_id, 0);
        if unsafe { PostThreadMessageW(thread_id, WM_QUIT, 0, 0) } == 0 && !handle.is_finished() {
            return Err("hotkey shutdown message failed".into());
        }
        match handle.join() {
            Ok(Ok(())) => Ok(()),
            Ok(Err(message)) => Err(message.into()),
            Err(_) => Err("native hotkey thread panicked".into()),
        }
    }
}

impl Drop for NativeHotkey {
    fn drop(&mut self) {
        let _ = self.shutdown();
    }
}

fn hotkey_loop(
    callback: impl Fn(usize, u32) + Send + 'static,
    ready: mpsc::Sender<Result<u32, String>>,
) -> Result<(), String> {
    if let Err(error) = crate::reader::require_guest() {
        let _ = ready.send(Err(error.to_string()));
        return Ok(());
    }
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    let _ = unsafe { PeekMessageW(&mut msg, ptr::null_mut(), 0, 0, PM_NOREMOVE) };
    if unsafe { RegisterHotKey(ptr::null_mut(), HOTKEY_ID, REGISTER_MODIFIERS, HOTKEY_VK) } == 0 {
        let code = unsafe { GetLastError() };
        let _ = ready.send(Err(format!("RegisterHotKey failed: {code}")));
        return Ok(());
    }
    let thread_id = unsafe { GetCurrentThreadId() };
    if ready.send(Ok(thread_id)).is_err() {
        let _ = unsafe { UnregisterHotKey(ptr::null_mut(), HOTKEY_ID) };
        return Ok(());
    }
    let loop_result = loop {
        let got = unsafe { GetMessageW(&mut msg, ptr::null_mut(), 0, 0) };
        if got == 0 {
            break Ok(());
        }
        if got == -1 {
            let code = unsafe { GetLastError() };
            break Err(format!("GetMessageW failed: {code}"));
        }
        if !hotkey_message_matches(
            msg.message,
            msg.wParam,
            msg.lParam,
            HOTKEY_ID,
            MESSAGE_MODIFIERS,
            HOTKEY_VK,
        ) {
            continue;
        }
        let foreground = unsafe { GetForegroundWindow() };
        let root = if foreground.is_null() {
            ptr::null_mut()
        } else {
            unsafe { GetAncestor(foreground, GA_ROOT) }
        };
        let mut pid = 0u32;
        if !root.is_null() {
            let _ = unsafe { GetWindowThreadProcessId(root, &mut pid) };
        }
        if let Some((hwnd, pid)) = foreground_hotkey_target(foreground as usize, root as usize, pid)
        {
            if catch_unwind(AssertUnwindSafe(|| callback(hwnd, pid))).is_err() {
                break Err("hotkey callback panicked".into());
            }
        }
    };
    if unsafe { UnregisterHotKey(ptr::null_mut(), HOTKEY_ID) } == 0 {
        let code = unsafe { GetLastError() };
        return Err(format!("UnregisterHotKey failed: {code}"));
    }
    loop_result
}

pub(crate) fn send_chord(hwnd: HWND, pid: u32) -> Result<(), Box<dyn Error>> {
    crate::reader::require_guest()?;
    let foreground = unsafe { GetForegroundWindow() };
    let foreground_root = if foreground.is_null() {
        ptr::null_mut()
    } else {
        unsafe { GetAncestor(foreground, GA_ROOT) }
    };
    let hwnd_root = if hwnd.is_null() {
        ptr::null_mut()
    } else {
        unsafe { GetAncestor(hwnd, GA_ROOT) }
    };
    let mut foreground_pid = 0u32;
    if !foreground_root.is_null() {
        let _ = unsafe { GetWindowThreadProcessId(foreground_root, &mut foreground_pid) };
    }
    if !chord_target_matches(
        pid,
        hwnd_root as usize,
        foreground_root as usize,
        foreground_pid,
    ) {
        return Err(
            "synthetic chord refused: foreground top-level window is not the supplied editor process"
                .into(),
        );
    }
    inject_chord()
}

fn wait_for_hotkey() -> Result<(), Box<dyn Error>> {
    let deadline = Instant::now() + WAIT_LIMIT;
    let mut msg: MSG = unsafe { std::mem::zeroed() };
    loop {
        let peeked =
            unsafe { PeekMessageW(&mut msg, ptr::null_mut(), WM_HOTKEY, WM_HOTKEY, PM_NOREMOVE) };
        if peeked != 0 {
            if !hotkey_message_matches(
                msg.message,
                msg.wParam,
                msg.lParam,
                HOTKEY_ID,
                MESSAGE_MODIFIERS,
                HOTKEY_VK,
            ) {
                return Err("unexpected WM_HOTKEY on the guest hotkey thread".into());
            }
            let removed =
                unsafe { PeekMessageW(&mut msg, ptr::null_mut(), WM_HOTKEY, WM_HOTKEY, PM_REMOVE) };
            if removed == 0
                || !hotkey_message_matches(
                    msg.message,
                    msg.wParam,
                    msg.lParam,
                    HOTKEY_ID,
                    MESSAGE_MODIFIERS,
                    HOTKEY_VK,
                )
            {
                return Err("WM_HOTKEY could not be consumed".into());
            }
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("timed out waiting for the synthetic WM_HOTKEY".into());
        }
        thread::sleep(WAIT_STEP);
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn lparam(modifiers: u32, vk: u32) -> isize {
        ((vk << 16) | (modifiers & 0xFFFF)) as isize
    }

    #[test]
    fn fixed_chord_is_exact_and_balanced() {
        assert_eq!(HOTKEY_ID, 0x5041);
        assert_eq!(REGISTER_MODIFIERS, MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT);
        assert_eq!(MESSAGE_MODIFIERS, MOD_CONTROL | MOD_SHIFT);
        assert_eq!(HOTKEY_VK, VK_F8 as u32);
        assert_eq!(
            CHORD,
            [
                KeyStroke {
                    vk: VK_CONTROL,
                    up: false
                },
                KeyStroke {
                    vk: VK_SHIFT,
                    up: false
                },
                KeyStroke {
                    vk: VK_F8,
                    up: false
                },
                KeyStroke {
                    vk: VK_F8,
                    up: true
                },
                KeyStroke {
                    vk: VK_SHIFT,
                    up: true
                },
                KeyStroke {
                    vk: VK_CONTROL,
                    up: true
                },
            ]
        );
        assert_eq!(
            RELEASE_CHORD,
            [
                KeyStroke {
                    vk: VK_F8,
                    up: true
                },
                KeyStroke {
                    vk: VK_SHIFT,
                    up: true
                },
                KeyStroke {
                    vk: VK_CONTROL,
                    up: true
                },
            ]
        );
    }

    #[test]
    fn fixed_chord_maps_to_keyboard_inputs() {
        let inputs = key_inputs(&CHORD);
        assert_eq!(inputs.len(), 6);
        for (input, stroke) in inputs.iter().zip(CHORD) {
            assert_eq!(input.r#type, INPUT_KEYBOARD);
            let ki = unsafe { input.Anonymous.ki };
            assert_eq!(ki.wVk, stroke.vk);
            assert_eq!(ki.wScan, 0);
            assert_eq!(ki.dwFlags, stroke_flags(stroke.up));
            assert_eq!(ki.time, 0);
            assert_eq!(ki.dwExtraInfo, 0);
        }
        assert_eq!(stroke_flags(false), 0);
        assert_eq!(stroke_flags(true), KEYEVENTF_KEYUP);
    }

    #[test]
    fn message_requires_exact_id_modifiers_and_vk() {
        let good = lparam(MESSAGE_MODIFIERS, HOTKEY_VK);
        assert!(hotkey_message_matches(
            WM_HOTKEY,
            HOTKEY_ID as usize,
            good,
            HOTKEY_ID,
            MESSAGE_MODIFIERS,
            HOTKEY_VK
        ));
        assert!(!hotkey_message_matches(
            WM_HOTKEY + 1,
            HOTKEY_ID as usize,
            good,
            HOTKEY_ID,
            MESSAGE_MODIFIERS,
            HOTKEY_VK
        ));
        assert!(!hotkey_message_matches(
            WM_HOTKEY,
            (HOTKEY_ID + 1) as usize,
            good,
            HOTKEY_ID,
            MESSAGE_MODIFIERS,
            HOTKEY_VK
        ));
        assert!(!hotkey_message_matches(
            WM_HOTKEY,
            HOTKEY_ID as usize,
            lparam(MOD_CONTROL, HOTKEY_VK),
            HOTKEY_ID,
            MESSAGE_MODIFIERS,
            HOTKEY_VK
        ));
        assert!(!hotkey_message_matches(
            WM_HOTKEY,
            HOTKEY_ID as usize,
            lparam(MESSAGE_MODIFIERS | MOD_NOREPEAT, HOTKEY_VK),
            HOTKEY_ID,
            MESSAGE_MODIFIERS,
            HOTKEY_VK
        ));
        assert!(!hotkey_message_matches(
            WM_HOTKEY,
            HOTKEY_ID as usize,
            lparam(MESSAGE_MODIFIERS, HOTKEY_VK + 1),
            HOTKEY_ID,
            MESSAGE_MODIFIERS,
            HOTKEY_VK
        ));
        assert!(!hotkey_message_matches(
            WM_HOTKEY,
            HOTKEY_ID as usize,
            lparam(HOTKEY_VK, MESSAGE_MODIFIERS),
            HOTKEY_ID,
            MESSAGE_MODIFIERS,
            HOTKEY_VK
        ));
    }

    #[test]
    fn editor_must_be_foreground_owned_top_level_on_registration_thread() {
        assert!(editor_is_eligible(true, true, true, true));
        assert!(!editor_is_eligible(false, true, true, true));
        assert!(!editor_is_eligible(true, false, true, true));
        assert!(!editor_is_eligible(true, true, false, true));
        assert!(!editor_is_eligible(true, true, true, false));
        assert!(!editor_is_eligible(true, false, false, false));

        assert!(same_registration_thread(7, 7));
        assert!(!same_registration_thread(7, 8));
        assert!(!same_registration_thread(0, 0));
    }

    #[test]
    fn native_hotkey_rejects_missing_foreground_window_or_pid() {
        assert_eq!(
            foreground_hotkey_target(0x10, 0x10, 4242),
            Some((0x10, 4242))
        );
        assert_eq!(foreground_hotkey_target(0, 0x10, 4242), None);
        assert_eq!(foreground_hotkey_target(0x10, 0, 4242), None);
        assert_eq!(foreground_hotkey_target(0x10, 0x10, 0), None);
        assert_eq!(foreground_hotkey_target(0, 0, 0), None);
    }

    #[test]
    fn send_chord_requires_matching_foreground_process_and_root() {
        assert!(chord_target_matches(4242, 0x100, 0x100, 4242));
        assert!(!chord_target_matches(0, 0x100, 0x100, 0));
        assert!(!chord_target_matches(0, 0x100, 0x100, 4242));
        assert!(!chord_target_matches(4242, 0, 0x100, 4242));
        assert!(!chord_target_matches(4242, 0x100, 0, 4242));
        assert!(!chord_target_matches(4242, 0x100, 0x200, 4242));
        assert!(!chord_target_matches(4242, 0x100, 0x100, 1111));
    }
}

//! Guest-only synthetic global hotkey lab. It registers exactly one fixed
//! chord, injects only that chord, and accepts only the matching thread
//! `WM_HOTKEY`. It installs no hooks and never observes or simulates any
//! other key.

use std::{
    error::Error,
    ptr, thread,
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
            GetAncestor, GetForegroundWindow, GetWindowThreadProcessId, PeekMessageW, GA_ROOT, MSG,
            PM_NOREMOVE, PM_REMOVE, WM_HOTKEY,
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
}

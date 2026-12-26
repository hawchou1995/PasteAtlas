#![cfg(windows)]
//! Guest-only native EDIT paste target. Clipboard writes belong to the caller.

pub(crate) mod peer;
use std::{cell::Cell, error::Error, ptr, time::Duration};

use windows_sys::Win32::UI::{
    Shell::{DefSubclassProc, SetWindowSubclass},
    WindowsAndMessaging::{WM_IME_ENDCOMPOSITION, WM_IME_STARTCOMPOSITION, WM_NCDESTROY},
};
use windows_sys::Win32::{
    Foundation::{GetLastError, ERROR_CLASS_ALREADY_EXISTS, HINSTANCE, HWND, LPARAM, WPARAM},
    Graphics::Gdi::{GetSysColorBrush, COLOR_WINDOW},
    System::{
        DataExchange::{GetClipboardOwner, GetClipboardSequenceNumber},
        LibraryLoader::GetModuleHandleW,
        Threading::GetCurrentProcessId,
    },
    UI::{
        Controls::{EM_GETSEL, EM_SETSEL},
        Input::Ime::{ImmGetCompositionStringW, ImmGetContext, ImmReleaseContext, GCS_COMPSTR},
        Input::KeyboardAndMouse::{GetFocus, SetActiveWindow, SetFocus},
        WindowsAndMessaging::{
            BringWindowToTop, CreateWindowExW, DefWindowProcW, DestroyWindow, GetClientRect,
            GetForegroundWindow, GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId,
            LoadCursorW, RegisterClassW, SendMessageW, SetForegroundWindow, ShowWindow,
            ES_AUTOVSCROLL, ES_MULTILINE, IDC_ARROW, SW_SHOW, SW_SHOWNOACTIVATE, WM_PASTE,
            WNDCLASSW, WS_BORDER, WS_CHILD, WS_CLIPCHILDREN, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
        },
    },
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

const PREFIX: &str = "Paste3000 prefix [";
const SUFFIX: &str = "] Paste3000 suffix";
const MAX_TEXT_CHARS: i32 = 1_048_576;

pub(crate) struct GuestEditor {
    hwnd: HWND,
    edit: HWND,
    inserted_utf16_units: Cell<usize>,
}

impl GuestEditor {
    pub(crate) fn create() -> Result<Self> {
        crate::reader::require_guest()?;

        let instance = unsafe { GetModuleHandleW(ptr::null()) } as HINSTANCE;
        if instance.is_null() {
            return Err(format!("GetModuleHandleW failed: {}", unsafe { GetLastError() }).into());
        }
        let class_name = wide("Paste3000GuestEditorWindow");
        unsafe {
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(editor_proc);
            wc.hInstance = instance;
            wc.hCursor = LoadCursorW(ptr::null_mut(), IDC_ARROW);
            wc.hbrBackground = GetSysColorBrush(COLOR_WINDOW);
            wc.lpszClassName = class_name.as_ptr();
            if RegisterClassW(&wc) == 0 {
                let code = GetLastError();
                if code != ERROR_CLASS_ALREADY_EXISTS {
                    return Err(format!("RegisterClassW failed: {code}").into());
                }
            }
        }

        let title = wide("Paste3000 Synthetic Editor");
        let top = unsafe {
            CreateWindowExW(
                0,
                class_name.as_ptr(),
                title.as_ptr(),
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                24,
                96,
                560,
                360,
                ptr::null_mut(),
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if top.is_null() {
            return Err(
                format!("CreateWindowExW top failed: {}", unsafe { GetLastError() }).into(),
            );
        }
        let guard = TopGuard(top);

        let mut rect: windows_sys::Win32::Foundation::RECT = unsafe { std::mem::zeroed() };
        unsafe { GetClientRect(top, &mut rect) };
        let static_w = (rect.right - rect.left - 24).max(80);
        let static_h = (rect.bottom - rect.top - 24).max(60);
        let static_class = wide("STATIC");
        let container = unsafe {
            CreateWindowExW(
                0,
                static_class.as_ptr(),
                ptr::null(),
                WS_CHILD | WS_VISIBLE,
                12,
                12,
                static_w,
                static_h,
                top,
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if container.is_null() {
            return Err(format!("CreateWindowExW STATIC failed: {}", unsafe {
                GetLastError()
            })
            .into());
        }

        let initial = wide(&format!("{PREFIX}{SUFFIX}"));
        let edit_class = wide("EDIT");
        let edit = unsafe {
            CreateWindowExW(
                0,
                edit_class.as_ptr(),
                initial.as_ptr(),
                WS_CHILD | WS_VISIBLE | WS_BORDER | (ES_MULTILINE | ES_AUTOVSCROLL) as u32,
                12,
                12,
                (static_w - 24).max(60),
                (static_h - 24).max(40),
                container,
                ptr::null_mut(),
                instance,
                ptr::null(),
            )
        };
        if edit.is_null() {
            return Err(
                format!("CreateWindowExW EDIT failed: {}", unsafe { GetLastError() }).into(),
            );
        }

        if unsafe { SetWindowSubclass(edit, Some(composition_proc), 1, 0) } == 0 {
            return Err("editor composition callback failed".into());
        }
        unsafe { ShowWindow(top, SW_SHOWNOACTIVATE) };
        let hwnd = guard.0;
        std::mem::forget(guard);
        Ok(Self {
            hwnd,
            edit,
            inserted_utf16_units: Cell::new(0),
        })
    }

    pub(crate) fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub(crate) fn activate(&self) -> Result<()> {
        for _ in 0..20 {
            unsafe {
                ShowWindow(self.hwnd, SW_SHOW);
                BringWindowToTop(self.hwnd);
                SetForegroundWindow(self.hwnd);
                SetActiveWindow(self.hwnd);
                SetFocus(self.edit);
            }
            if self.is_focused() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        Err("editor foreground window/process/focus verification failed".into())
    }

    pub(crate) fn is_focused(&self) -> bool {
        if self.hwnd.is_null() || self.edit.is_null() {
            return false;
        }
        let foreground = unsafe { GetForegroundWindow() };
        if foreground.is_null() {
            return false;
        }
        let mut pid = 0u32;
        unsafe { GetWindowThreadProcessId(foreground, &mut pid) };
        focus_context_matches(
            foreground == self.hwnd,
            pid == unsafe { GetCurrentProcessId() },
            unsafe { GetFocus() } == self.edit,
        )
    }

    pub(crate) fn ime_available(&self) -> bool {
        if self.edit.is_null() {
            return false;
        }
        let himc = unsafe { ImmGetContext(self.edit) };
        if himc.is_null() {
            return false;
        }
        unsafe { ImmReleaseContext(self.edit, himc) };
        true
    }

    pub(crate) fn paste_text(&self, expected: &str, sequence: u32) -> Result<()> {
        crate::reader::require_guest()?;
        self.check_clipboard_context(sequence)?;
        self.check_no_composition()?;

        self.select_replacement()?;
        self.check_no_composition()?;
        self.check_clipboard_context(sequence)?;
        unsafe { SendMessageW(self.edit, WM_PASTE, 0, 0) };
        self.check_clipboard_context(sequence)?;
        self.verify_replacement(expected)
    }

    fn select_replacement(&self) -> Result<()> {
        self.check_no_composition()?;
        let (start, end) = selection_range(self.inserted_utf16_units.get());
        unsafe {
            SendMessageW(self.edit, EM_SETSEL, start, end as LPARAM);
        }
        let mut sel_start = u32::MAX;
        let mut sel_end = u32::MAX;
        unsafe {
            SendMessageW(
                self.edit,
                EM_GETSEL,
                (&mut sel_start as *mut u32) as usize as WPARAM,
                (&mut sel_end as *mut u32) as isize as LPARAM,
            );
        }
        if sel_start as usize != start || sel_end as usize != end {
            return Err("editor selection range mismatch before WM_PASTE".into());
        }

        Ok(())
    }

    fn verify_replacement(&self, expected: &str) -> Result<()> {
        let actual = read_text(self.edit)?;
        if !matches_document(&actual, expected) {
            return Err(
                "pasted editor text did not match fixed affixes and expected Unicode".into(),
            );
        }
        self.inserted_utf16_units
            .set(expected.encode_utf16().count());
        Ok(())
    }

    pub(crate) fn probe_composition(&self, expected: &str, sequence: u32) -> Result<()> {
        self.check_clipboard_context(sequence)?;
        self.check_no_composition()?;
        let before = read_text(self.edit)?;
        // Test only the message boundary, independent of installed language packs.
        unsafe { SendMessageW(self.edit, WM_IME_STARTCOMPOSITION, 0, 0) };
        let blocked = COMPOSING.get() == self.edit && self.paste_text(expected, sequence).is_err();
        unsafe { SendMessageW(self.edit, WM_IME_ENDCOMPOSITION, 0, 0) };
        if !blocked || read_text(self.edit)? != before {
            return Err("IME composition gate failed".into());
        }
        self.check_no_composition()
    }

    pub(crate) fn close(mut self) -> Result<()> {
        self.destroy()
    }

    fn check_clipboard_context(&self, sequence: u32) -> Result<()> {
        if !self.is_focused() {
            return Err("editor is not foreground and focused before paste".into());
        }
        let owner_is_self = unsafe { GetClipboardOwner() } == self.hwnd;
        let current_seq = unsafe { GetClipboardSequenceNumber() };
        if !owned_sequence_matches(owner_is_self, current_seq, sequence) {
            return Err("clipboard owner is not editor HWND or sequence changed".into());
        }
        Ok(())
    }

    fn check_no_composition(&self) -> Result<()> {
        if COMPOSING.get() == self.edit {
            return Err("IME composition is active".into());
        }
        let himc = unsafe { ImmGetContext(self.edit) };
        if himc.is_null() {
            return Ok(());
        }
        let bytes = unsafe { ImmGetCompositionStringW(himc, GCS_COMPSTR, ptr::null_mut(), 0) };
        unsafe { ImmReleaseContext(self.edit, himc) };
        // IMM_ERROR_NODATA (-1) is normal when no composition exists.
        if bytes < -1 {
            return Err("IME composition string query failed".into());
        }
        if composition_active(true, bytes) {
            return Err("IME composition text is active; refusing WM_PASTE".into());
        }
        Ok(())
    }

    fn destroy(&mut self) -> Result<()> {
        if self.hwnd.is_null() {
            return Ok(());
        }
        if unsafe { DestroyWindow(self.hwnd) } == 0 {
            return Err(format!("DestroyWindow failed: {}", unsafe { GetLastError() }).into());
        }
        self.hwnd = ptr::null_mut();
        self.edit = ptr::null_mut();
        Ok(())
    }
}

unsafe extern "system" fn editor_proc(hwnd: HWND, msg: u32, w: WPARAM, l: LPARAM) -> isize {
    if msg == WM_PASTE {
        return std::panic::catch_unwind(|| crate::guest_clipboard::transfer::receive(hwnd))
            .unwrap_or(false) as isize;
    }
    unsafe { DefWindowProcW(hwnd, msg, w, l) }
}

thread_local! { static COMPOSING: Cell<HWND> = const { Cell::new(ptr::null_mut()) }; }
unsafe extern "system" fn composition_proc(
    hwnd: HWND,
    msg: u32,
    w: WPARAM,
    l: LPARAM,
    _: usize,
    _: usize,
) -> isize {
    match msg {
        WM_IME_STARTCOMPOSITION => COMPOSING.set(hwnd),
        WM_IME_ENDCOMPOSITION | WM_NCDESTROY => COMPOSING.set(ptr::null_mut()),
        _ => {}
    }
    unsafe { DefSubclassProc(hwnd, msg, w, l) }
}

impl Drop for GuestEditor {
    fn drop(&mut self) {
        let _ = self.destroy();
    }
}

struct TopGuard(HWND);

impl Drop for TopGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { DestroyWindow(self.0) };
        }
    }
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn read_text(edit: HWND) -> Result<String> {
    let len = unsafe { GetWindowTextLengthW(edit) };
    if !(0..=MAX_TEXT_CHARS).contains(&len) {
        return Err("editor text length out of bounds".into());
    }
    let mut buf = vec![0u16; (len + 1) as usize];
    let copied = unsafe { GetWindowTextW(edit, buf.as_mut_ptr(), len + 1) };
    if copied < 0 {
        return Err("GetWindowTextW failed".into());
    }
    Ok(String::from_utf16(&buf[..copied as usize])?)
}

fn owned_sequence_matches(owner_is_self: bool, current_seq: u32, expected_seq: u32) -> bool {
    owner_is_self && current_seq == expected_seq
}

fn focus_context_matches(
    foreground_is_self: bool,
    foreground_in_process: bool,
    focus_is_edit: bool,
) -> bool {
    foreground_is_self && foreground_in_process && focus_is_edit
}

fn composition_active(has_context: bool, comp_bytes: i32) -> bool {
    has_context && comp_bytes > 0
}

fn selection_range(inserted_utf16_units: usize) -> (usize, usize) {
    let start = PREFIX.encode_utf16().count();
    (start, start + inserted_utf16_units)
}

fn matches_document(actual: &str, expected: &str) -> bool {
    let mut expected_doc = String::with_capacity(PREFIX.len() + expected.len() + SUFFIX.len());
    expected_doc.push_str(PREFIX);
    expected_doc.push_str(expected);
    expected_doc.push_str(SUFFIX);
    actual == expected_doc
        && actual
            .strip_prefix(PREFIX)
            .and_then(|rest| rest.strip_suffix(SUFFIX))
            == Some(expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_delivery_needs_the_original_focus_and_clipboard() {
        let target = peer::Target {
            root: 10,
            edit: 11,
            pid: 12,
        };
        assert!(target.accepts(10, 11, 12, (20, 22), (20, 22)));
        assert!(!target.accepts(13, 11, 12, (20, 22), (20, 22)));
        assert!(!target.accepts(10, 11, 13, (20, 22), (20, 22)));
        assert!(!target.accepts(10, 15, 12, (20, 22), (20, 22)));
        assert!(!target.accepts(10, 11, 12, (20, 22), (21, 22)));
        assert!(!target.accepts(10, 11, 12, (20, 22), (20, 23)));
        assert!(!target.accepts(10, 11, 12, (0, 0), (0, 0)));
    }

    #[test]
    fn owner_and_sequence_must_match_exactly() {
        assert!(owned_sequence_matches(true, 42, 42));
        assert!(!owned_sequence_matches(false, 42, 42));
        assert!(!owned_sequence_matches(true, 41, 42));
        assert!(!owned_sequence_matches(true, 43, 42));
        assert!(!owned_sequence_matches(true, 0, 42));
    }

    #[test]
    fn foreground_process_and_child_focus_all_required() {
        assert!(focus_context_matches(true, true, true));
        assert!(!focus_context_matches(false, true, true));
        assert!(!focus_context_matches(true, false, true));
        assert!(!focus_context_matches(true, true, false));
    }

    #[test]
    fn ime_composition_guard_distinguishes_missing_context() {
        assert!(composition_active(true, 2));
        assert!(composition_active(true, 10));
        assert!(!composition_active(true, 0));
        assert!(!composition_active(true, -1));
        assert!(!composition_active(false, 0));
        assert!(!composition_active(false, 8));
    }

    #[test]
    fn selection_tracks_utf16_code_units_between_fixed_edges() {
        let prefix_units = PREFIX.encode_utf16().count();
        assert_eq!(selection_range(0), (prefix_units, prefix_units));
        let inserted = "α🙂中".encode_utf16().count();
        assert_eq!(inserted, 4);
        assert_eq!(selection_range(inserted), (prefix_units, prefix_units + 4));
    }

    #[test]
    fn document_requires_exact_unicode_and_untouched_affixes() {
        for text in [
            "Paste3000 signal alpha",
            "样本🙂 café",
            "line1\r\nline2",
            "",
        ] {
            let doc = format!("{PREFIX}{text}{SUFFIX}");
            assert!(matches_document(&doc, text));
            assert!(!matches_document(&doc, &format!(" {text}")));
            assert!(!matches_document(&format!("{doc} "), text));
        }
        assert!(!matches_document(
            "x Paste3000 prefix [] Paste3000 suffix",
            ""
        ));
        assert!(!matches_document("Paste3000 prefix [] changed suffix", ""));
    }
}

//! Fixed formats delivered to the test editor. No registration or read on startup.
use super::*;
use crate::{
    guest_editor::GuestEditor,
    guest_formats::{self, Format},
};
use std::{
    cell::Cell,
    path::{Path, PathBuf},
};
use windows_sys::Win32::{
    System::DataExchange::RegisterClipboardFormatW,
    UI::WindowsAndMessaging::{GetForegroundWindow, SendMessageW, WM_PASTE},
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub(crate) fn selected(editor: &GuestEditor, text: &str) -> Result<u32> {
    crate::reader::require_guest()?;
    if !editor.is_focused()
        || ![Sample::Alpha, Sample::Unicode]
            .iter()
            .any(|s| s.text() == text)
    {
        return Err("refused paste target or text".into());
    }
    Ok(write_synthetic(editor.hwnd(), text)?)
}

struct Receipt {
    target: HWND,
    seq: u32,
    kind: Format,
    code: u32,
    bytes: usize,
    file: PathBuf,
}

// The message carries no pointers. Only one synchronous delivery can be armed
// on the editor thread and it is consumed before any Win32 read can re-enter.
thread_local! { static ARMED: Cell<Option<Receipt>> = const { Cell::new(None) }; }

pub(crate) fn receive(hwnd: HWND) -> bool {
    let Some(r) = ARMED.take() else { return false };
    if hwnd != r.target
        || unsafe { GetForegroundWindow() } != hwnd
        || open_clipboard_with_timeout(hwnd).is_err()
    {
        return false;
    }
    let _open = ClipboardOpenGuard;
    if !owned_sequence_matches(
        unsafe { GetClipboardOwner() } == hwnd,
        unsafe { GetClipboardSequenceNumber() },
        r.seq,
    ) {
        return false;
    }
    let handle = unsafe { GetClipboardData(r.code) };
    if handle.is_null() || !(r.bytes..=65536).contains(&unsafe { GlobalSize(handle) }) {
        return false;
    }
    let addr = unsafe { GlobalLock(handle) };
    if addr.is_null() {
        return false;
    }
    let _lock = GlobalLockGuard { handle };
    // Read the known written length, excluding allocator padding.
    let data = unsafe { std::slice::from_raw_parts(addr.cast::<u8>(), r.bytes) };
    guest_formats::verify(r.kind, data, &r.file)
}

pub(crate) fn deliver(editor: &GuestEditor, kind: Format, file: &Path) -> Result<()> {
    crate::reader::require_guest()?;
    if !editor.is_focused() {
        return Err("format target is not focused".into());
    }
    let (code, plain) = match kind {
        Format::Html => (
            unsafe { RegisterClipboardFormatW(windows_sys::w!("HTML Format")) },
            Some("Paste3000 HTML 片段 & marker"),
        ),
        Format::Rtf => (
            unsafe { RegisterClipboardFormatW(windows_sys::w!("Rich Text Format")) },
            Some("Paste3000 RTF 中文"),
        ),
        Format::Image => (8, None), // CF_DIB
        Format::File => (15, None), // CF_HDROP
    };
    let data = guest_formats::payload(kind, file);
    let target = editor.hwnd();
    let seq = publish(target, code, &data, plain)?;
    if !editor.is_focused() {
        return Err("format target changed".into());
    }
    ARMED.set(Some(Receipt {
        target,
        seq,
        kind,
        code,
        bytes: data.len(),
        file: file.to_owned(),
    }));
    let result = unsafe { SendMessageW(target, WM_PASTE, 0, 0) };
    if ARMED.take().is_some() || result != 1 {
        return Err("format receiver rejected WM_PASTE".into());
    }
    if let Some(text) = plain {
        editor.paste_text(text, seq)?;
    }
    Ok(())
}

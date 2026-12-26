//! Guest-only synthetic clipboard event lab. It never reads an existing
//! clipboard payload: the listener writes a fixed sample under its own HWND
//! and accepts only that owned, sequence-matched `WM_CLIPBOARDUPDATE`.

use std::{
    cell::Cell,
    error::Error,
    panic::{catch_unwind, AssertUnwindSafe},
    ptr,
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering},
        Arc, Condvar, Mutex, MutexGuard, TryLockError,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::{
        GetLastError, GlobalFree, ERROR_CLASS_ALREADY_EXISTS, HANDLE, HGLOBAL, HINSTANCE, HWND,
        LPARAM, LRESULT, WPARAM,
    },
    System::{
        DataExchange::{
            AddClipboardFormatListener, CloseClipboard, EmptyClipboard, GetClipboardData,
            GetClipboardOwner, GetClipboardSequenceNumber, OpenClipboard,
            RemoveClipboardFormatListener, SetClipboardData,
        },
        LibraryLoader::GetModuleHandleW,
        Memory::{GlobalAlloc, GlobalLock, GlobalSize, GlobalUnlock},
    },
    UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW,
        MsgWaitForMultipleObjects, PeekMessageW, PostMessageW, RegisterClassW, TranslateMessage,
        HWND_MESSAGE, MSG, PM_REMOVE, QS_ALLINPUT, WNDCLASSW,
    },
};

const SAMPLE_ALPHA: &str = "Paste3000 signal alpha";
const SAMPLE_BETA: &str = "Paste3000 signal beta";
const SAMPLE_FILTERED: &str = "   ";

const CF_UNICODETEXT_FORMAT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;
const GMEM_ZEROINIT: u32 = 0x0040;

const WM_APP_CAPTURE: u32 = 0x8000 + 1;
const WM_APP_STOP: u32 = 0x8000 + 2;
const WM_CLIPBOARDUPDATE_MSG: u32 = 0x031D;

const MAX_CLIPBOARD_BYTES: usize = 256;
const START_TIMEOUT: Duration = Duration::from_secs(5);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);
const STOP_TIMEOUT: Duration = Duration::from_secs(3);
const CLIPBOARD_RETRY: Duration = Duration::from_millis(200);
const RETRY_INTERVAL: Duration = Duration::from_millis(2);
const IDLE_WAIT_MS: u32 = 1000;

/// Fixed synthetic samples. No caller-supplied clipboard text is accepted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sample {
    Alpha,
    Beta,
    Filtered,
}

impl Sample {
    fn text(self) -> &'static str {
        match self {
            Self::Alpha => SAMPLE_ALPHA,
            Self::Beta => SAMPLE_BETA,
            Self::Filtered => SAMPLE_FILTERED,
        }
    }
}

struct Shared {
    state: Mutex<State>,
    cv: Condvar,
    stop: AtomicBool,
    update_pending: AtomicBool,
    hwnd: AtomicIsize,
}

impl Shared {
    fn new() -> Self {
        Self {
            state: Mutex::new(State {
                pending: None,
                next_id: 0,
                ready: false,
                stopped: false,
                error: None,
            }),
            cv: Condvar::new(),
            stop: AtomicBool::new(false),
            update_pending: AtomicBool::new(false),
            hwnd: AtomicIsize::new(0),
        }
    }
}

struct State {
    pending: Option<Request>,
    next_id: u64,
    ready: bool,
    stopped: bool,
    error: Option<String>,
}

struct Request {
    id: u64,
    sample: Sample,
    expected_seq: Option<u32>,
    delivered_seq: Option<u32>,
    outcome: Option<Result<String, String>>,
}

struct Inner {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

// The listener window is thread-affine. The Arc outlives the window guard,
// which clears this pointer before the worker thread exits.
thread_local! {
    static ACTIVE_SHARED: Cell<*const Shared> = Cell::new(ptr::null());
}

/// Synthetic clipboard listener; construct only through [`Listener::start`].
pub struct Listener {
    inner: Option<Inner>,
}

impl Listener {
    pub fn start() -> std::result::Result<Self, Box<dyn Error>> {
        super::reader::require_guest()?;

        let shared = Arc::new(Shared::new());
        let thread_shared = Arc::clone(&shared);
        let handle = thread::Builder::new()
            .name("paste3000-guest-clipboard".into())
            .spawn(move || run_listener(thread_shared))?;

        let deadline = Instant::now() + START_TIMEOUT;
        let mut st = lock_state(&shared);
        let started = loop {
            if let Some(err) = st.error.take() {
                break Err(err);
            }
            if st.ready {
                break Ok(());
            }
            if st.stopped {
                break Err("clipboard listener exited during startup".to_string());
            }
            let now = Instant::now();
            if now >= deadline {
                break Err("timed out starting clipboard listener".to_string());
            }
            let (guard, _) = shared
                .cv
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            st = guard;
        };
        drop(st);

        if let Err(err) = started {
            shared.stop.store(true, Ordering::Release);
            let hwnd = shared.hwnd.load(Ordering::Acquire) as HWND;
            if !hwnd.is_null() {
                unsafe { PostMessageW(hwnd, WM_APP_STOP, 0, 0) };
            }
            let _ = handle.join();
            return Err(err.into());
        }

        Ok(Self {
            inner: Some(Inner {
                shared,
                thread: Some(handle),
            }),
        })
    }

    pub fn capture(&self, sample: Sample) -> std::result::Result<String, Box<dyn Error>> {
        let inner = self
            .inner
            .as_ref()
            .ok_or("clipboard listener is not running")?;
        let shared = &inner.shared;

        let id = {
            let mut st = lock_state(shared);
            if st.stopped || st.error.is_some() {
                return Err("clipboard listener is not running".into());
            }
            if st.pending.is_some() {
                return Err("clipboard capture already in progress".into());
            }
            let id = st.next_id;
            st.next_id = st.next_id.wrapping_add(1);
            st.pending = Some(Request {
                id,
                sample,
                expected_seq: None,
                delivered_seq: None,
                outcome: None,
            });
            id
        };

        let hwnd = shared.hwnd.load(Ordering::Acquire) as HWND;
        if hwnd.is_null() {
            cancel_pending(shared, id);
            return Err("clipboard listener window is not available".into());
        }
        if unsafe { PostMessageW(hwnd, WM_APP_CAPTURE, id as WPARAM, 0) } == 0 {
            cancel_pending(shared, id);
            return Err("failed to dispatch synthetic clipboard request".into());
        }

        let deadline = Instant::now() + CAPTURE_TIMEOUT;
        let mut st = lock_state(shared);
        loop {
            let outcome = match st.pending.as_mut() {
                Some(req) if req.id == id => req.outcome.take(),
                _ => None,
            };
            if let Some(outcome) = outcome {
                st.pending = None;
                return match outcome {
                    Ok(text) => Ok(text),
                    Err(err) => Err(err.into()),
                };
            }
            if !st.pending.as_ref().is_some_and(|req| req.id == id) {
                return Err("clipboard capture was cancelled".into());
            }
            let now = Instant::now();
            if now >= deadline {
                st.pending = None;
                return Err("timed out waiting for WM_CLIPBOARDUPDATE".into());
            }
            let (guard, _) = shared
                .cv
                .wait_timeout(st, deadline - now)
                .unwrap_or_else(|e| e.into_inner());
            st = guard;
        }
    }

    pub fn stop(mut self) -> std::result::Result<(), Box<dyn Error>> {
        match self.inner.take() {
            Some(inner) => inner.shutdown(),
            None => Ok(()),
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        if let Some(inner) = self.inner.take() {
            let _ = inner.shutdown();
        }
    }
}

impl Inner {
    fn shutdown(mut self) -> std::result::Result<(), Box<dyn Error>> {
        let mut errors = Vec::new();
        self.shared.stop.store(true, Ordering::Release);
        let hwnd = self.shared.hwnd.load(Ordering::Acquire) as HWND;
        if !hwnd.is_null() {
            unsafe { PostMessageW(hwnd, WM_APP_STOP, 0, 0) };
        }

        {
            let mut st = lock_state(&self.shared);
            if let Some(req) = st.pending.as_mut() {
                if req.outcome.is_none() {
                    req.outcome = Some(Err("clipboard listener stopped".into()));
                }
            }
            self.shared.cv.notify_all();

            let deadline = Instant::now() + STOP_TIMEOUT;
            while !st.stopped {
                let now = Instant::now();
                if now >= deadline {
                    errors.push("listener did not acknowledge stop in time".to_string());
                    break;
                }
                let (guard, _) = self
                    .shared
                    .cv
                    .wait_timeout(st, deadline - now)
                    .unwrap_or_else(|e| e.into_inner());
                st = guard;
            }
            if let Some(err) = st.error.take() {
                errors.push(err);
            }
        }

        if let Some(handle) = self.thread.take() {
            if handle.join().is_err() {
                errors.push("listener thread panicked".to_string());
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors.join("; ").into())
        }
    }
}

fn lock_state(shared: &Shared) -> MutexGuard<'_, State> {
    shared.state.lock().unwrap_or_else(|e| e.into_inner())
}

fn cancel_pending(shared: &Shared, id: u64) {
    let mut st = lock_state(shared);
    if st.pending.as_ref().is_some_and(|req| req.id == id) {
        st.pending = None;
    }
}

fn run_listener(shared: Arc<Shared>) {
    let outcome = catch_unwind(AssertUnwindSafe(|| run_listener_inner(&shared)));
    let mut st = lock_state(&shared);
    match outcome {
        Ok(Ok(())) => {}
        Ok(Err(err)) => {
            if st.error.is_none() {
                st.error = Some(err);
            }
        }
        Err(_) => {
            if st.error.is_none() {
                st.error = Some("listener thread panicked".to_string());
            }
        }
    }
    shared.hwnd.store(0, Ordering::Release);
    if let Some(req) = st.pending.as_mut() {
        if req.outcome.is_none() {
            req.outcome = Some(Err("clipboard listener stopped".into()));
        }
    }
    st.stopped = true;
    shared.cv.notify_all();
}

fn run_listener_inner(shared: &Arc<Shared>) -> Result<(), String> {
    let instance = unsafe { GetModuleHandleW(ptr::null()) } as HINSTANCE;
    if instance.is_null() {
        return Err("GetModuleHandleW failed".to_string());
    }
    let class_name: Vec<u16> = "Paste3000GuestClipboardListener\0".encode_utf16().collect();
    let window_name: Vec<u16> = "Paste3000GuestClipboardListener\0".encode_utf16().collect();

    unsafe {
        let mut wc: WNDCLASSW = std::mem::zeroed();
        wc.lpfnWndProc = Some(wnd_proc);
        wc.hInstance = instance;
        wc.lpszClassName = class_name.as_ptr();
        if RegisterClassW(&wc) == 0 {
            let code = GetLastError();
            if code != ERROR_CLASS_ALREADY_EXISTS {
                return Err(format!("RegisterClassW failed: {code}"));
            }
        }
    }

    ACTIVE_SHARED.with(|cell| cell.set(Arc::as_ptr(shared)));
    let hwnd = unsafe {
        CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            ptr::null_mut(),
            instance,
            ptr::null(),
        )
    };
    if hwnd.is_null() {
        ACTIVE_SHARED.with(|cell| cell.set(ptr::null()));
        return Err(format!("CreateWindowExW failed: {}", unsafe {
            GetLastError()
        }));
    }

    let mut guard = WindowGuard {
        hwnd,
        listener_registered: false,
    };
    shared.hwnd.store(hwnd as isize, Ordering::Release);
    if unsafe { AddClipboardFormatListener(hwnd) } == 0 {
        return Err(format!("AddClipboardFormatListener failed: {}", unsafe {
            GetLastError()
        }));
    }
    guard.listener_registered = true;

    {
        let mut st = lock_state(shared);
        st.ready = true;
        shared.cv.notify_all();
    }

    let mut msg: MSG = unsafe { std::mem::zeroed() };
    let loop_result = loop {
        if shared.stop.load(Ordering::Acquire) {
            break Ok(());
        }
        let wait =
            unsafe { MsgWaitForMultipleObjects(0, ptr::null(), 0, IDLE_WAIT_MS, QS_ALLINPUT) };
        if wait == u32::MAX {
            break Err(format!("MsgWaitForMultipleObjects failed: {}", unsafe {
                GetLastError()
            }));
        }
        loop {
            if unsafe { PeekMessageW(&mut msg, hwnd, 0, 0, PM_REMOVE) } == 0 {
                break;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
            if shared.stop.load(Ordering::Acquire) {
                break;
            }
        }
    };

    let close_result = guard.close();
    shared.hwnd.store(0, Ordering::Release);
    match (loop_result, close_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(err), Ok(())) | (Ok(()), Err(err)) => Err(err),
        (Err(loop_err), Err(close_err)) => Err(format!("{loop_err}; {close_err}")),
    }
}

unsafe extern "system" fn wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_APP_CAPTURE => {
            let id = wparam as u64;
            ACTIVE_SHARED.with(|cell| {
                let shared = cell.get();
                if !shared.is_null() {
                    handle_capture_request(&*shared, hwnd, id);
                }
            });
            0
        }
        WM_CLIPBOARDUPDATE_MSG => {
            ACTIVE_SHARED.with(|cell| {
                let shared = cell.get();
                if shared.is_null() {
                    return;
                }
                let shared = &*shared;
                // A synchronous update can re-enter while the write path holds
                // the lock; defer it instead of deadlocking.
                match shared.state.try_lock() {
                    Ok(mut st) => handle_clipboard_update(shared, hwnd, &mut st),
                    Err(TryLockError::WouldBlock) => {
                        shared.update_pending.store(true, Ordering::Release);
                    }
                    Err(_) => {
                        let mut st = lock_state(shared);
                        handle_clipboard_update(shared, hwnd, &mut st);
                    }
                }
            });
            0
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

struct WindowGuard {
    hwnd: HWND,
    listener_registered: bool,
}

impl WindowGuard {
    fn close(mut self) -> Result<(), String> {
        let mut error = None;
        if self.listener_registered {
            if unsafe { RemoveClipboardFormatListener(self.hwnd) } == 0 {
                error = Some(format!(
                    "RemoveClipboardFormatListener failed: {}",
                    unsafe { GetLastError() }
                ));
            }
            self.listener_registered = false;
        }
        if unsafe { DestroyWindow(self.hwnd) } == 0 {
            let code = unsafe { GetLastError() };
            let message = format!("DestroyWindow failed: {code}");
            error = Some(match error {
                Some(existing) => format!("{existing}; {message}"),
                None => message,
            });
        }
        self.hwnd = ptr::null_mut();
        ACTIVE_SHARED.with(|cell| cell.set(ptr::null()));
        match error {
            Some(err) => Err(err),
            None => Ok(()),
        }
    }
}

impl Drop for WindowGuard {
    fn drop(&mut self) {
        if self.hwnd.is_null() {
            return;
        }
        unsafe {
            if self.listener_registered {
                RemoveClipboardFormatListener(self.hwnd);
            }
            DestroyWindow(self.hwnd);
        }
        ACTIVE_SHARED.with(|cell| cell.set(ptr::null()));
    }
}

struct ClipboardOpenGuard;

impl Drop for ClipboardOpenGuard {
    fn drop(&mut self) {
        unsafe { CloseClipboard() };
    }
}

struct GlobalMemGuard {
    handle: HGLOBAL,
    owned: bool,
}

impl GlobalMemGuard {
    fn disarm(&mut self) {
        self.owned = false;
    }
}

impl Drop for GlobalMemGuard {
    fn drop(&mut self) {
        if self.owned {
            unsafe { GlobalFree(self.handle) };
        }
    }
}

struct GlobalLockGuard {
    handle: HGLOBAL,
}

impl Drop for GlobalLockGuard {
    fn drop(&mut self) {
        unsafe { GlobalUnlock(self.handle) };
    }
}

fn handle_capture_request(shared: &Shared, hwnd: HWND, id: u64) {
    let mut st = lock_state(shared);
    let sample = match st.pending.as_ref() {
        Some(req) if req.id == id && req.expected_seq.is_none() && req.outcome.is_none() => {
            req.sample
        }
        _ => return,
    };

    shared.update_pending.store(false, Ordering::Release);
    let seq = match write_synthetic(hwnd, sample.text()) {
        Ok(seq) => seq,
        Err(err) => {
            shared.update_pending.store(false, Ordering::Release);
            if let Some(req) = st.pending.as_mut() {
                if req.id == id && req.outcome.is_none() {
                    req.outcome = Some(Err(err));
                    shared.cv.notify_all();
                }
            }
            return;
        }
    };

    match st.pending.as_mut() {
        Some(req) if req.id == id && req.outcome.is_none() => {
            req.expected_seq = Some(seq);
        }
        _ => return,
    }

    if shared.update_pending.swap(false, Ordering::AcqRel) {
        handle_clipboard_update(shared, hwnd, &mut st);
    }
}

fn handle_clipboard_update(shared: &Shared, hwnd: HWND, st: &mut State) {
    let Some(req) = st.pending.as_mut() else {
        return;
    };
    if req.outcome.is_some() {
        return;
    }
    let Some(expected_seq) = req.expected_seq else {
        return;
    };

    // Check ownership and sequence while holding the state lock; a foreign
    // write is rejected before any clipboard payload is opened or read.
    let owner = unsafe { GetClipboardOwner() };
    let current_seq = unsafe { GetClipboardSequenceNumber() };
    if !owned_sequence_matches(owner == hwnd, current_seq, expected_seq) {
        req.outcome = Some(Err("clipboard changed by another owner".to_string()));
        shared.cv.notify_all();
        return;
    }
    if req.delivered_seq == Some(expected_seq) {
        return;
    }

    let sample = req.sample;
    let result = read_owned_text(hwnd, expected_seq, sample);
    req.delivered_seq = Some(expected_seq);
    req.outcome = Some(result);
    shared.cv.notify_all();
}

fn write_synthetic(hwnd: HWND, text: &str) -> Result<u32, String> {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = wide
        .len()
        .checked_mul(2)
        .ok_or_else(|| "synthetic text too large".to_string())?;
    if bytes == 0 || bytes > MAX_CLIPBOARD_BYTES {
        return Err("synthetic text exceeds clipboard bound".to_string());
    }

    open_clipboard_with_timeout(hwnd)?;
    let _open = ClipboardOpenGuard;

    if unsafe { EmptyClipboard() } == 0 {
        return Err("EmptyClipboard failed".to_string());
    }
    let hglobal = unsafe { GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, bytes) };
    if hglobal.is_null() {
        return Err("GlobalAlloc failed".to_string());
    }
    let mut mem = GlobalMemGuard {
        handle: hglobal,
        owned: true,
    };
    let locked = unsafe { GlobalLock(hglobal) };
    if locked.is_null() {
        return Err("GlobalLock failed".to_string());
    }
    {
        let _lock = GlobalLockGuard { handle: hglobal };
        unsafe { ptr::copy_nonoverlapping(wide.as_ptr(), locked as *mut u16, wide.len()) };
    }
    if unsafe { SetClipboardData(CF_UNICODETEXT_FORMAT, hglobal as HANDLE) }.is_null() {
        return Err("SetClipboardData failed".to_string());
    }
    mem.disarm();
    drop(_open);
    if unsafe { GetClipboardOwner() } != hwnd {
        return Err("clipboard ownership lost at write completion".into());
    }
    Ok(unsafe { GetClipboardSequenceNumber() })
}

fn read_owned_text(hwnd: HWND, expected_seq: u32, sample: Sample) -> Result<String, String> {
    open_clipboard_with_timeout(hwnd)?;
    let _open = ClipboardOpenGuard;

    let owner = unsafe { GetClipboardOwner() };
    let current_seq = unsafe { GetClipboardSequenceNumber() };
    if !owned_sequence_matches(owner == hwnd, current_seq, expected_seq) {
        return Err("clipboard ownership changed before read".to_string());
    }

    let handle = unsafe { GetClipboardData(CF_UNICODETEXT_FORMAT) };
    if handle.is_null() {
        return Err("synthetic clipboard text is unavailable".to_string());
    }
    let byte_len = unsafe { GlobalSize(handle as HGLOBAL) };
    let unit_count = bounded_unit_count(byte_len)
        .ok_or_else(|| "synthetic clipboard text size is out of bounds".to_string())?;
    let locked = unsafe { GlobalLock(handle as HGLOBAL) };
    if locked.is_null() {
        return Err("could not lock synthetic clipboard text".to_string());
    }
    let _lock = GlobalLockGuard {
        handle: handle as HGLOBAL,
    };
    // GlobalSize can include allocator padding outside the written value.
    let written = sample.text().encode_utf16().count() + 1;
    if unit_count < written {
        return Err("truncated synthetic clipboard text".into());
    }
    let units = unsafe { std::slice::from_raw_parts(locked as *const u16, written) };
    decode_whitelisted(sample, units)
        .ok_or_else(|| "clipboard text is not the whitelisted synthetic sample".to_string())
}

fn open_clipboard_with_timeout(hwnd: HWND) -> Result<(), String> {
    let deadline = Instant::now() + CLIPBOARD_RETRY;
    loop {
        if unsafe { OpenClipboard(hwnd) } != 0 {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err("timed out opening clipboard".to_string());
        }
        thread::sleep(RETRY_INTERVAL);
    }
}

fn owned_sequence_matches(owner_is_self: bool, current_seq: u32, expected_seq: u32) -> bool {
    owner_is_self && current_seq == expected_seq
}

fn bounded_unit_count(byte_len: usize) -> Option<usize> {
    if byte_len == 0 || byte_len % 2 != 0 || byte_len > MAX_CLIPBOARD_BYTES {
        None
    } else {
        Some(byte_len / 2)
    }
}

/// Decode the clipboard UTF-16 text only if it exactly matches the requested
/// sample; trailing padding after the NUL is ignored because GlobalSize may
/// include extra allocated bytes.
fn decode_whitelisted(sample: Sample, units: &[u16]) -> Option<String> {
    let mut expected = sample.text().encode_utf16();
    let mut end = None;
    for (index, &unit) in units.iter().enumerate() {
        if unit == 0 {
            if expected.next().is_none() {
                end = Some(index);
            }
            break;
        }
        if expected.next() != Some(unit) {
            return None;
        }
    }
    let end = end?;
    String::from_utf16(&units[..end]).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn terminated(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    #[test]
    fn samples_are_fixed_and_bounded() {
        assert_eq!(Sample::Alpha.text(), "Paste3000 signal alpha");
        assert_eq!(Sample::Beta.text(), "Paste3000 signal beta");
        assert_eq!(Sample::Filtered.text(), "   ");
        for sample in [Sample::Alpha, Sample::Beta, Sample::Filtered] {
            let bytes = (sample.text().encode_utf16().count() + 1) * 2;
            assert!(bytes <= MAX_CLIPBOARD_BYTES);
            let decoded = decode_whitelisted(sample, &terminated(sample.text()));
            assert_eq!(decoded.as_deref(), Some(sample.text()));
        }
    }

    #[test]
    fn whitelist_rejects_everything_else() {
        let alpha = terminated(Sample::Alpha.text());
        assert!(decode_whitelisted(Sample::Beta, &alpha).is_none());
        assert!(
            decode_whitelisted(Sample::Alpha, &terminated("Paste3000 signal alpha ")).is_none()
        );
        assert!(decode_whitelisted(Sample::Alpha, &terminated("Paste3000 signal alph")).is_none());
        assert!(decode_whitelisted(Sample::Filtered, &terminated("    ")).is_none());
        assert!(decode_whitelisted(Sample::Alpha, &[]).is_none());
        let unterminated: Vec<u16> = Sample::Alpha.text().encode_utf16().collect();
        assert!(decode_whitelisted(Sample::Alpha, &unterminated).is_none());
        let mut padded = alpha;
        padded.push(0);
        padded.push(0x41);
        assert_eq!(
            decode_whitelisted(Sample::Alpha, &padded).as_deref(),
            Some("Paste3000 signal alpha")
        );
        let beta = terminated("Paste3000 signal beta");
        assert_eq!(
            decode_whitelisted(Sample::Beta, &beta).as_deref(),
            Some("Paste3000 signal beta")
        );
    }

    #[test]
    fn ownership_and_sequence_must_both_match() {
        assert!(owned_sequence_matches(true, 7, 7));
        assert!(!owned_sequence_matches(false, 7, 7));
        assert!(!owned_sequence_matches(true, 8, 7));
        assert!(!owned_sequence_matches(false, 8, 7));
    }

    #[test]
    fn clipboard_reads_are_bounded_and_even() {
        assert_eq!(bounded_unit_count(0), None);
        assert_eq!(bounded_unit_count(1), None);
        assert_eq!(bounded_unit_count(8), Some(4));
        assert_eq!(
            bounded_unit_count(MAX_CLIPBOARD_BYTES),
            Some(MAX_CLIPBOARD_BYTES / 2)
        );
        assert_eq!(bounded_unit_count(MAX_CLIPBOARD_BYTES + 2), None);
        assert_eq!(bounded_unit_count(usize::MAX), None);
    }
}

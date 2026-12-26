//! Only the guest-owned editor and one outstanding write are eligible.
use super::{read_owned_text, write_synthetic, Listener, Sample, CAPTURE_TIMEOUT};
use std::{
    error::Error,
    sync::atomic::Ordering,
    sync::mpsc::{self, Receiver},
    time::Instant,
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::DataExchange::{GetClipboardOwner, GetClipboardSequenceNumber},
    UI::WindowsAndMessaging::GetWindowThreadProcessId,
};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub(super) struct Notification {
    hwnd: usize,
    pid: u32,
    sequence: u32,
}
impl Notification {
    pub(super) fn current() -> Self {
        let hwnd = unsafe { GetClipboardOwner() };
        let mut pid = 0;
        if !hwnd.is_null() {
            unsafe { GetWindowThreadProcessId(hwnd, &mut pid) };
        }
        Self {
            hwnd: hwnd as usize,
            pid,
            sequence: unsafe { GetClipboardSequenceNumber() },
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Update {
    Copy(u32),
    Suppressed(u32),
}

pub(super) struct OriginGate {
    editor: (usize, u32),
    own: Option<(usize, u32)>,
    last: u32,
}
impl OriginGate {
    pub(super) fn new(hwnd: usize, pid: u32) -> Result<Self> {
        if hwnd == 0 || pid == 0 || pid == std::process::id() {
            return Err("invalid editor identity".into());
        }
        Ok(Self {
            editor: (hwnd, pid),
            own: None,
            last: 0,
        })
    }
    pub(super) fn written(&mut self, owner: usize, seq: u32) {
        self.own = Some((owner, seq));
    }
    pub(super) fn observe(&mut self, hwnd: usize, pid: u32, seq: u32) -> Option<Update> {
        if seq == 0 || seq == self.last {
            return None;
        }
        let event = if pid == std::process::id() && self.own == Some((hwnd, seq)) {
            Update::Suppressed(seq)
        } else if self.editor == (hwnd, pid) {
            Update::Copy(seq)
        } else {
            return None;
        };
        self.own = None;
        self.last = seq;
        Some(event)
    }
}

/// Fixed samples for native EDIT, Edge and RichEdit in a disposable VM.
pub(crate) fn source_copy(hwnd: HWND, sample: Sample) -> Result<()> {
    crate::reader::require_guest()?;
    write_synthetic(hwnd, sample.text())?;
    Ok(())
}

pub(crate) fn publish_fixture(kind: crate::guest_formats::Format) -> Result<()> {
    use crate::guest_formats::{payload, Format};
    use std::io::{BufRead, Write};
    use windows_sys::Win32::System::DataExchange::RegisterClipboardFormatW;
    crate::reader::require_guest()?;
    let temp =
        std::path::PathBuf::from(std::env::var_os("RUNNER_TEMP").ok_or("missing guest root")?);
    if !temp.is_absolute() {
        return Err("invalid runner root".into());
    }
    let folder = tempfile::Builder::new()
        .prefix("paste3000-publish-")
        .tempdir_in(temp)?;
    let file = folder.path().join("Paste3000 sample 文件.txt");
    if kind == Format::File {
        std::fs::File::create_new(&file)?.write_all(b"Paste3000 disposable fixture")?;
    }
    let code = match kind {
        Format::Html => unsafe { RegisterClipboardFormatW(windows_sys::w!("HTML Format")) },
        Format::Rtf => unsafe { RegisterClipboardFormatW(windows_sys::w!("Rich Text Format")) },
        Format::Image => 8,
        Format::File => 15,
    };
    if code == 0 {
        return Err("format registration failed".into());
    }
    let listener = Listener::start()?;
    let hwnd = listener.window()?;
    let seq = super::publish(hwnd, code, &payload(kind, &file), None)?;
    println!("PUBLISH_READY {seq}");
    std::io::stdout().flush()?;
    let (tx, rx) = mpsc::sync_channel(1);
    std::thread::spawn(move || {
        let line = std::io::stdin().lock().lines().next();
        let _ = tx.send(matches!(line, Some(Ok(s)) if s == "DONE"));
    });
    if !rx.recv_timeout(std::time::Duration::from_secs(60))? {
        return Err("missing publisher acknowledgement".into());
    }
    listener.stop()?;
    folder.close()?;
    Ok(())
}

pub(crate) struct Resident {
    listener: Listener,
    events: Receiver<Notification>,
    gate: OriginGate,
}

impl Listener {
    pub(super) fn window(&self) -> Result<HWND> {
        let inner = self.inner.as_ref().ok_or("no listener")?;
        let hwnd = inner.shared.hwnd.load(Ordering::Acquire) as HWND;
        if hwnd.is_null() {
            return Err("no listener HWND".into());
        }
        Ok(hwnd)
    }
}

impl Resident {
    pub(crate) fn start(hwnd: usize, pid: u32) -> Result<Self> {
        let gate = OriginGate::new(hwnd, pid)?;
        let listener = Listener::start()?;
        let (tx, events) = mpsc::sync_channel(16);
        let inner = listener.inner.as_ref().ok_or("missing listener")?;
        super::lock_state(&inner.shared).observer = Some(tx);
        Ok(Self {
            listener,
            events,
            gate,
        })
    }

    fn next(&mut self) -> Result<Update> {
        let deadline = Instant::now() + CAPTURE_TIMEOUT;
        loop {
            let left = deadline
                .checked_duration_since(Instant::now())
                .ok_or("resident notification timeout")?;
            let n = self.events.recv_timeout(left)?;
            if let Some(update) = self.gate.observe(n.hwnd, n.pid, n.sequence) {
                return Ok(update);
            }
        }
    }

    pub(crate) fn copy(&mut self) -> Result<Sample> {
        let Update::Copy(seq) = self.next()? else {
            return Err("unexpected suppressed copy".into());
        };
        let (hwnd, pid) = self.gate.editor;
        let n = Notification::current();
        if (n.hwnd, n.pid, n.sequence) != (hwnd, pid, seq) {
            return Err("editor copy changed".into());
        }
        for sample in [Sample::Alpha, Sample::Unicode] {
            if read_owned_text(hwnd as HWND, seq, sample).is_ok() {
                return Ok(sample);
            }
        }
        Err("unknown editor sample".into())
    }

    pub(crate) fn writeback(&mut self, text: &str) -> Result<(usize, u32)> {
        if ![Sample::Alpha, Sample::Unicode]
            .iter()
            .any(|s| s.text() == text)
        {
            return Err("unexpected selection text".into());
        }
        let owner = self.listener.window()?;
        let seq = write_synthetic(owner, text)?;
        self.gate.written(owner as usize, seq);
        if self.next()? != Update::Suppressed(seq) {
            return Err("missing writeback notification".into());
        }
        Ok((owner as usize, seq))
    }

    pub(crate) fn stop(self) -> Result<()> {
        self.listener.stop()
    }
}

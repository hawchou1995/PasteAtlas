//! Private editor subprocess. Only fixed commands and numeric identity cross the pipes.
use super::{GuestEditor, Result};
use crate::{
    guest_clipboard::{source_copy, Sample},
    reader,
};
use std::{
    env,
    io::{self, BufRead, Write},
    process::{Child, Command, Stdio},
    sync::mpsc::{self, Receiver},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::{
    Foundation::HWND,
    System::DataExchange::{GetClipboardOwner, GetClipboardSequenceNumber},
    UI::WindowsAndMessaging::*,
};

#[derive(Clone, Copy)]
pub(crate) struct Target {
    pub(crate) root: usize,
    pub(super) edit: usize,
    pub(crate) pid: u32,
}
impl Target {
    pub(super) fn accepts(
        self,
        foreground: usize,
        focus: usize,
        pid: u32,
        expected: (usize, u32),
        actual: (usize, u32),
    ) -> bool {
        self.root != 0
            && self.edit != 0
            && self.pid != 0
            && (self.root, self.edit, self.pid) == (foreground, focus, pid)
            && expected.0 != 0
            && expected.1 != 0
            && expected == actual
    }

    fn state(self) -> Result<(usize, usize, u32)> {
        let mut pid = 0;
        let mut edit_pid = 0;
        let mut info = GUITHREADINFO::default();
        info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
        unsafe {
            let tid = GetWindowThreadProcessId(self.root as HWND, &mut pid);
            if tid == 0
                || pid != self.pid
                || GetWindowThreadProcessId(self.edit as HWND, &mut edit_pid) != tid
                || edit_pid != self.pid
                || GetAncestor(self.edit as HWND, GA_ROOT) != self.root as HWND
                || GetGUIThreadInfo(tid, &mut info) == 0
            {
                return Err("peer identity changed".into());
            }
            Ok((GetForegroundWindow() as usize, info.hwndFocus as usize, pid))
        }
    }

    pub(crate) fn focused(self) -> bool {
        self.state()
            .is_ok_and(|s| s == (self.root, self.edit, self.pid))
    }

    fn validate(self, expected: (usize, u32)) -> Result<()> {
        let (fg, focus, pid) = self.state()?;
        let actual = unsafe { (GetClipboardOwner() as usize, GetClipboardSequenceNumber()) };
        if !self.accepts(fg, focus, pid, expected, actual) {
            return Err("peer focus or clipboard changed".into());
        }
        Ok(())
    }

    pub(crate) fn paste(self, expected: (usize, u32)) -> Result<()> {
        self.validate(expected)?;
        let mut result = 0;
        if unsafe {
            SendMessageTimeoutW(
                self.edit as HWND,
                WM_PASTE,
                0,
                0,
                SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT,
                2000,
                &mut result,
            )
        } == 0
        {
            return Err("remote WM_PASTE timed out".into());
        }
        self.validate(expected)
    }
}

pub(crate) struct Peer {
    process: Child,
    replies: Receiver<String>,
    pub(crate) target: Target,
    pub(crate) requests: usize,
}

impl Peer {
    pub(crate) fn start() -> Result<Self> {
        reader::require_guest()?;
        let mut process = Command::new(env::current_exe()?)
            .arg("--guest-editor-child")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let (sender, replies) = mpsc::sync_channel(2);
        let stdout = process.stdout.take().ok_or("no child output")?;
        thread::spawn(move || {
            for line in io::BufReader::new(stdout)
                .lines()
                .map_while(std::result::Result::ok)
            {
                if line.len() > 100 || sender.send(line).is_err() {
                    break;
                }
            }
        });
        let pid = process.id();
        let mut peer = Self {
            process,
            replies,
            requests: 0,
            target: Target {
                root: 0,
                edit: 0,
                pid,
            },
        };
        let init = peer.replies.recv_timeout(Duration::from_secs(10))?;
        let fields: Vec<_> = init.split_whitespace().collect();
        if fields.len() != 3 || fields[0] != "EDITOR" {
            return Err("peer handshake failed".into());
        }
        peer.target.root = fields[1].parse()?;
        peer.target.edit = fields[2].parse()?;
        peer.target.state()?;
        peer.restore()?;
        Ok(peer)
    }

    pub(crate) fn request(&mut self, command: &str) -> Result<()> {
        self.requests += 1;
        let pipe = self.process.stdin.as_mut().ok_or("peer closed")?;
        writeln!(pipe, "{command}")?;
        pipe.flush()?;
        if self.replies.recv_timeout(Duration::from_secs(5))? != "OK" {
            return Err("editor check failed".into());
        }
        Ok(())
    }

    pub(crate) fn restore(&mut self) -> Result<()> {
        self.target.state()?;
        unsafe {
            AllowSetForegroundWindow(self.target.pid);
            SetForegroundWindow(self.target.root as HWND);
        }
        self.request("FOCUS")?;
        if !self.target.focused() {
            return Err("peer restoration failed".into());
        }
        Ok(())
    }

    pub(crate) fn close(mut self) -> Result<()> {
        self.request("CLOSE")?;
        if !self.process.wait()?.success() {
            return Err("editor shutdown failed".into());
        }
        Ok(())
    }
}
impl Drop for Peer {
    fn drop(&mut self) {
        if let Ok(None) = self.process.try_wait() {
            let _ = self.process.kill();
        }
        let _ = self.process.wait();
    }
}

pub(crate) fn run() -> Result<()> {
    reader::require_guest()?;
    let editor = GuestEditor::create()?;
    let (tx, rx) = mpsc::sync_channel(1);
    thread::spawn(move || {
        for line in io::stdin()
            .lock()
            .lines()
            .map_while(std::result::Result::ok)
        {
            if line.len() > 16 || tx.send(line).is_err() {
                break;
            }
        }
    });
    println!("EDITOR {} {}", editor.hwnd() as usize, editor.edit as usize);
    io::stdout().flush()?;
    let until = Instant::now() + Duration::from_secs(120);
    loop {
        if Instant::now() >= until {
            return Err("editor deadline".into());
        }
        let mut msg = MSG::default();
        for _ in 0..64 {
            if unsafe { PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) } == 0 {
                break;
            }
            unsafe {
                TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
        let cmd = match rx.recv_timeout(Duration::from_millis(2)) {
            Ok(cmd) => cmd,
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => return Err("editor pipe closed".into()),
        };
        match cmd.as_str() {
            "FOCUS" => editor.activate()?,
            "COPY_A" | "COPY_U" if editor.is_focused() => source_copy(
                editor.hwnd(),
                if cmd == "COPY_A" {
                    Sample::Alpha
                } else {
                    Sample::Unicode
                },
            )?,
            "SELECT" if editor.is_focused() => editor.select_replacement()?,
            "CHECK_A" | "CHECK_U" if editor.is_focused() => {
                editor.verify_replacement(if cmd == "CHECK_A" {
                    Sample::Alpha.text()
                } else {
                    Sample::Unicode.text()
                })?
            }
            "CLOSE" => {
                editor.close()?;
                println!("OK");
                io::stdout().flush()?;
                return Ok(());
            }
            _ => return Err("peer command or focus rejected".into()),
        }
        println!("OK");
        io::stdout().flush()?;
    }
}

#!/usr/bin/env python3
"""Isolated Windows GitHub-hosted guest test using real Microsoft Edge via Playwright.

Usage: python test-native-browser-guest.py <native-exe>
Pure helpers in this module are importable without Playwright, Win32, or GUI access.
"""
import asyncio
import ctypes
from ctypes import wintypes
import json
import math
import os
from pathlib import Path, PureWindowsPath
import re
import shutil
import sys
import tempfile
import time

EXPECTED_HTML_TEXT = "Paste3000 HTML 片段 & marker"
EXPECTED_FILE_NAME = "Paste3000 sample 文件.txt"
EXPECTED_FILE_BYTES = b"Paste3000 disposable fixture"
# Top-down RGBA for guest_formats.rs 2x2 bottom-up 24-bit BGR DIB.
DIB_EXPECTED_RGBA = (
    70, 80, 90, 255, 230, 235, 240, 255,
    10, 20, 30, 255, 40, 50, 60, 255,
)
BOLD_INLINE_TAGS = frozenset({"STRONG", "B", "SPAN"})
MAX_SEQUENCE = 0xFFFFFFFF
FORMATS = ("html", "image", "file")
PUBLISH_FLAGS = {
    "html": "--guest-publish-html",
    "image": "--guest-publish-image",
    "file": "--guest-publish-file",
}
REPORT_DIR_NAME = "paste3000-native-host-report"
MAX_PNG_BYTES = 16 * 1024 * 1024

SAFE_STAGES = frozenset(
    {
        "init", "env", "playwright", "edge-launch", "edge-verify", "page-setup",
        "report", "screenshot", "cleanup", "pass",
    }
    | {
        f"{fmt}-{step}"
        for fmt in FORMATS
        for step in ("launch", "ready", "owner", "focus", "paste", "verify", "done")
    }
)

HTML_INFO_KEYS = frozenset({
    "paragraphCount", "elementTags", "text", "paragraphText",
    "display", "marginTop", "marginBottom", "fontSize", "fontWeight",
})
IMAGE_INFO_KEYS = frozenset({"imageCount", "width", "height", "pixels"})
FILE_INFO_KEYS = frozenset({
    "fileCount", "nameMatches", "sizeMatches", "contentMatches", "rendered",
})
FORMAT_REPORT_KEYS = frozenset({
    "ownerVerified", "sequenceVerified", "foregroundVerified",
    "pasteVerified", "exitZero", "pasteEvents",
})
REPORT_KEYS = frozenset({
    "schemaVersion", "ok", "stage", "edgeVerified", "networkDisabled",
    "externalRequests", "ownedPages", "publisherProcessesCleaned", "formats",
})
READY_RE = re.compile(rb"PUBLISH_READY ([1-9][0-9]*)\r?\n")
PX_RE = re.compile(r"(?:\d+\.?\d*|\.\d+)px")
WEIGHT_RE = re.compile(r"\d+(?:\.\d+)?")


class BrowserGuestError(RuntimeError):
    """Failure carrying only a fixed safe stage token, never raw logs or content."""

    def __init__(self, stage):
        safe = stage if type(stage) is str and stage in SAFE_STAGES else "init"
        self.stage = safe
        super().__init__(f"native browser guest failed at safe stage: {safe}")


def _pos_int(value):
    return type(value) is int and value > 0


def _bounded_int(value, low, high):
    return type(value) is int and low <= value <= high


def parse_exe_arg(argv):
    if not isinstance(argv, (list, tuple)) or len(argv) != 1:
        raise ValueError("expected exactly one native exe positional argument")
    arg = argv[0]
    if (
        type(arg) is not str
        or not arg
        or "\x00" in arg
        or arg.startswith("-")
        or not arg.lower().endswith(".exe")
    ):
        raise ValueError("expected a native .exe path without extra arguments")
    return arg


def is_absolute_windows_path(value):
    if type(value) is not str or not value or "\x00" in value:
        return False
    return PureWindowsPath(value).is_absolute()


def validate_guest_env(env):
    try:
        ok = (
            env.get("GITHUB_ACTIONS") == "true"
            and env.get("RUNNER_ENVIRONMENT") == "github-hosted"
            and env.get("RUNNER_OS") == "Windows"
        )
    except AttributeError:
        ok = False
    if not ok:
        raise ValueError("requires disposable GitHub-hosted Windows environment")
    temp = env.get("RUNNER_TEMP") if hasattr(env, "get") else None
    if not is_absolute_windows_path(temp):
        raise ValueError("RUNNER_TEMP must be an absolute Windows path")
    return temp


def parse_ready_bytes(raw):
    if type(raw) is not bytes or len(raw) > 64 or b"\x00" in raw:
        raise ValueError("invalid ready line")
    match = READY_RE.fullmatch(raw)
    if not match:
        raise ValueError("invalid ready line")
    seq = int(match.group(1))
    if not (1 <= seq <= MAX_SEQUENCE):
        raise ValueError("sequence out of range")
    return seq


def check_focus_snapshot(snapshot, *, publisher_pid, expected_seq, edge_pids, guard_pid):
    params_ok = (
        _pos_int(publisher_pid)
        and _pos_int(guard_pid)
        and publisher_pid != guard_pid
        and isinstance(edge_pids, (set, frozenset))
        and len(edge_pids) > 0
        and all(_pos_int(p) for p in edge_pids)
        and publisher_pid not in edge_pids
        and type(expected_seq) is int
        and 1 <= expected_seq <= MAX_SEQUENCE
    )
    if not params_ok or not isinstance(snapshot, dict):
        return {"owner": False, "sequence": False, "foreground": False}
    owner_hwnd = snapshot.get("ownerHwnd")
    owner_pid = snapshot.get("ownerPid")
    sequence = snapshot.get("sequence")
    fg_hwnd = snapshot.get("foregroundHwnd")
    fg_pid = snapshot.get("foregroundPid")
    owner_ok = bool(_pos_int(owner_hwnd) and _pos_int(owner_pid) and owner_pid == publisher_pid)
    seq_ok = bool(type(sequence) is int and sequence == expected_seq)
    fg_ok = bool(
        _pos_int(fg_hwnd)
        and _pos_int(fg_pid)
        and fg_hwnd != owner_hwnd
        and fg_pid in edge_pids
        and fg_pid != publisher_pid
        and fg_pid != guard_pid
    )
    return {"owner": owner_ok, "sequence": seq_ok, "foreground": fg_ok}


def parse_css_px(value):
    if type(value) is not str or not PX_RE.fullmatch(value):
        return None
    number = float(value[:-2])
    if not math.isfinite(number) or number < 0:
        return None
    return number


def is_bold_weight(value):
    if type(value) is not str:
        return False
    if value == "bold":
        return True
    if not WEIGHT_RE.fullmatch(value):
        return False
    weight = float(value)
    return 600.0 <= weight <= 1000.0


def verify_html_dom(info):
    if not isinstance(info, dict) or frozenset(info) != HTML_INFO_KEYS:
        return False
    tags = info["elementTags"]
    if (
        not isinstance(tags, list)
        or len(tags) != 2
        or any(type(t) is not str for t in tags)
        or tags[0] != "P"
        or tags[1] not in BOLD_INLINE_TAGS
    ):
        return False
    margin_top = parse_css_px(info["marginTop"])
    margin_bottom = parse_css_px(info["marginBottom"])
    font_size = parse_css_px(info["fontSize"])
    return (
        _bounded_int(info["paragraphCount"], 1, 1)
        and info["text"] == EXPECTED_HTML_TEXT
        and info["paragraphText"] == EXPECTED_HTML_TEXT
        and type(info["text"]) is str
        and info["display"] == "block"
        and margin_top is not None
        and margin_top > 0
        and margin_bottom is not None
        and margin_bottom > 0
        and font_size is not None
        and font_size > 0
        and is_bold_weight(info["fontWeight"])
    )


def verify_image_result(result):
    if not isinstance(result, dict) or frozenset(result) != IMAGE_INFO_KEYS:
        return False
    pixels = result["pixels"]
    if not isinstance(pixels, (list, tuple)) or len(pixels) != len(DIB_EXPECTED_RGBA):
        return False
    if any(type(p) is not int or p < 0 or p > 255 for p in pixels):
        return False
    return (
        _bounded_int(result["imageCount"], 1, 1)
        and _bounded_int(result["width"], 2, 2)
        and _bounded_int(result["height"], 2, 2)
        and tuple(pixels) == DIB_EXPECTED_RGBA
    )


def verify_file_result(result):
    if not isinstance(result, dict) or frozenset(result) != FILE_INFO_KEYS:
        return False
    if not _bounded_int(result["fileCount"], 1, 1):
        return False
    for key in ("nameMatches", "sizeMatches", "contentMatches", "rendered"):
        if type(result[key]) is not bool or result[key] is not True:
            return False
    return True


def new_report():
    return {
        "schemaVersion": 1,
        "ok": False,
        "stage": "init",
        "edgeVerified": False,
        "networkDisabled": False,
        "externalRequests": 0,
        "ownedPages": 0,
        "publisherProcessesCleaned": 0,
        "formats": {
            fmt: {
                "ownerVerified": False,
                "sequenceVerified": False,
                "foregroundVerified": False,
                "pasteVerified": False,
                "exitZero": False,
                "pasteEvents": 0,
            }
            for fmt in FORMATS
        },
    }


def validate_report(report):
    def fail():
        raise ValueError("report failed whitelist validation")

    if not isinstance(report, dict) or frozenset(report) != REPORT_KEYS:
        fail()
    if type(report["schemaVersion"]) is not int or report["schemaVersion"] != 1:
        fail()
    if type(report["ok"]) is not bool:
        fail()
    if type(report["stage"]) is not str or report["stage"] not in SAFE_STAGES:
        fail()
    if type(report["edgeVerified"]) is not bool or type(report["networkDisabled"]) is not bool:
        fail()
    if not _bounded_int(report["externalRequests"], 0, 10000):
        fail()
    if not _bounded_int(report["ownedPages"], 0, 8):
        fail()
    if not _bounded_int(report["publisherProcessesCleaned"], 0, len(FORMATS)):
        fail()
    formats = report["formats"]
    if not isinstance(formats, dict) or frozenset(formats) != frozenset(FORMATS):
        fail()
    for fmt in FORMATS:
        row = formats[fmt]
        if not isinstance(row, dict) or frozenset(row) != FORMAT_REPORT_KEYS:
            fail()
        for key in ("ownerVerified", "sequenceVerified", "foregroundVerified", "pasteVerified", "exitZero"):
            if type(row[key]) is not bool:
                fail()
        if not _bounded_int(row["pasteEvents"], 0, 100):
            fail()
    if report["ok"]:
        if report["stage"] != "pass":
            fail()
        if not (
            report["edgeVerified"] is True
            and report["networkDisabled"] is True
            and report["externalRequests"] == 0
            and report["ownedPages"] >= 1
            and report["publisherProcessesCleaned"] == len(FORMATS)
        ):
            fail()
        for fmt in FORMATS:
            row = formats[fmt]
            if row["pasteEvents"] != 1 or not all(
                row[k] is True
                for k in (
                    "ownerVerified", "sequenceVerified", "foregroundVerified",
                    "pasteVerified", "exitZero",
                )
            ):
                fail()
    elif report["stage"] == "pass":
        fail()


def write_report_atomic(path, report):
    validate_report(report)
    target = Path(path)
    target.parent.mkdir(parents=True, exist_ok=True)
    tmp = target.with_name(target.name + ".tmp")
    try:
        with open(tmp, "w", encoding="utf-8", newline="\n") as handle:
            json.dump(report, handle, ensure_ascii=True, sort_keys=True, indent=2)
            handle.write("\n")
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp, target)
    except BaseException:
        try:
            tmp.unlink(missing_ok=True)
        except OSError:
            pass
        raise


def _write_bytes_atomic(target, data):
    tmp = target.with_name(target.name + ".tmp")
    try:
        with open(tmp, "wb") as handle:
            handle.write(data)
            handle.flush()
            os.fsync(handle.fileno())
        os.replace(tmp, target)
    except BaseException:
        try:
            tmp.unlink(missing_ok=True)
        except OSError:
            pass
        raise


def validate_png_bytes(data):
    return (
        type(data) is bytes
        and 33 <= len(data) <= MAX_PNG_BYTES
        and data.startswith(b"\x89PNG\r\n\x1a\n")
        and data[12:16] == b"IHDR"
        and data.endswith(b"IEND\xaeB\x60\x82")
    )


class _Win32Probe:
    """Read-only Win32 owner/sequence/foreground probe (never opens or reads payload)."""

    def __init__(self):
        if sys.platform != "win32":
            raise RuntimeError("Win32 probe requires Windows")
        u32 = ctypes.WinDLL("user32", use_last_error=True)
        u32.GetClipboardOwner.argtypes = []
        u32.GetClipboardOwner.restype = ctypes.c_void_p
        u32.GetForegroundWindow.argtypes = []
        u32.GetForegroundWindow.restype = ctypes.c_void_p
        u32.GetWindowThreadProcessId.argtypes = [ctypes.c_void_p, ctypes.POINTER(wintypes.DWORD)]
        u32.GetWindowThreadProcessId.restype = wintypes.DWORD
        u32.GetClipboardSequenceNumber.argtypes = []
        u32.GetClipboardSequenceNumber.restype = wintypes.DWORD
        self._u32 = u32

        k32 = ctypes.WinDLL("kernel32", use_last_error=True)
        k32.OpenProcess.argtypes = [wintypes.DWORD, wintypes.BOOL, wintypes.DWORD]
        k32.OpenProcess.restype = wintypes.HANDLE
        k32.GetExitCodeProcess.argtypes = [wintypes.HANDLE, ctypes.POINTER(wintypes.DWORD)]
        k32.GetExitCodeProcess.restype = wintypes.BOOL
        k32.CloseHandle.argtypes = [wintypes.HANDLE]
        k32.CloseHandle.restype = wintypes.BOOL
        self._k32 = k32

    def snapshot(self):
        owner = int(self._u32.GetClipboardOwner() or 0)
        fg = int(self._u32.GetForegroundWindow() or 0)
        owner_pid = wintypes.DWORD(0)
        fg_pid = wintypes.DWORD(0)
        if owner:
            self._u32.GetWindowThreadProcessId(ctypes.c_void_p(owner), ctypes.byref(owner_pid))
        if fg:
            self._u32.GetWindowThreadProcessId(ctypes.c_void_p(fg), ctypes.byref(fg_pid))
        return {
            "ownerHwnd": owner,
            "ownerPid": int(owner_pid.value),
            "sequence": int(self._u32.GetClipboardSequenceNumber()),
            "foregroundHwnd": fg,
            "foregroundPid": int(fg_pid.value),
        }

    def pid_running(self, pid):
        if not _pos_int(pid):
            return False
        handle = self._k32.OpenProcess(0x1000, False, pid)
        if not handle:
            return ctypes.get_last_error() == 5  # ACCESS_DENIED still implies a live process
        try:
            code = wintypes.DWORD(0)
            if not self._k32.GetExitCodeProcess(handle, ctypes.byref(code)):
                return False
            return code.value == 259  # STILL_ACTIVE
        finally:
            self._k32.CloseHandle(handle)


def _taskkill_path():
    root = os.environ.get("SystemRoot")
    if type(root) is str and root:
        candidate = Path(root) / "System32" / "taskkill.exe"
        if candidate.is_file():
            return str(candidate)
    return "taskkill.exe"


async def _kill_tree(pid):
    if not _pos_int(pid) or pid <= 4 or pid == os.getpid():
        return
    try:
        killer = await asyncio.wait_for(
            asyncio.create_subprocess_exec(
                _taskkill_path(), "/PID", str(pid), "/T", "/F",
                stdin=asyncio.subprocess.DEVNULL,
                stdout=asyncio.subprocess.DEVNULL,
                stderr=asyncio.subprocess.DEVNULL,
            ),
            timeout=5,
        )
        await asyncio.wait_for(killer.wait(), timeout=6)
    except BaseException:
        pass


def _close_proc_pipes(proc):
    try:
        if proc.stdin is not None and not proc.stdin.is_closing():
            proc.stdin.close()
    except BaseException:
        pass


async def _stop_publisher(proc):
    if proc.returncode is None:
        await _kill_tree(proc.pid)
        if proc.returncode is None:
            try:
                proc.kill()
            except BaseException:
                pass
        try:
            await asyncio.wait_for(proc.wait(), timeout=8)
        except BaseException:
            pass
    _close_proc_pipes(proc)
    return proc.returncode is not None


STATIC_HTML = """<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; img-src data: blob:; style-src 'unsafe-inline'; script-src 'none'; connect-src 'none'; font-src 'none'; media-src 'none'; object-src 'none'; base-uri 'none'; form-action 'none'">
<title>Paste3000 native host browser verification</title>
<style>
body { font-family: 'Segoe UI', sans-serif; margin: 16px; color: #1b1b1b; background: #fff; }
#browser-report { padding: 8px 12px; border: 1px solid #888; border-radius: 6px; max-width: 1040px; }
section { margin-bottom: 14px; }
[contenteditable] { border: 1px solid #4a6fa5; min-height: 44px; padding: 6px; margin: 4px 0; background: #fbfdff; }
output { font-weight: 600; margin-left: 6px; }
pre { white-space: pre-wrap; border: 1px dashed #999; padding: 6px; min-height: 22px; margin: 4px 0; }
</style>
</head>
<body>
<main id="browser-report">
<h2>Paste3000 native clipboard → real Edge paste verification</h2>
<section><h3>HTML</h3><div id="html-target" contenteditable="true" role="textbox" aria-label="HTML target"></div><output id="html-status">pending</output></section>
<section><h3>Image (CF_DIB)</h3><div id="image-target" contenteditable="true" role="textbox" aria-label="Image target"></div><output id="image-status">pending</output></section>
<section><h3>File (CF_HDROP)</h3><div id="file-target" contenteditable="true" role="textbox" aria-label="File target"></div><output id="file-status">pending</output><pre id="file-result">no file readback yet</pre></section>
</main>
</body>
</html>
"""


async def _setup_page_listeners(page):
    payload_arg = {
        "name": EXPECTED_FILE_NAME,
        "bytes": list(EXPECTED_FILE_BYTES),
    }
    await asyncio.wait_for(
        page.evaluate(
            """(cfg) => {
  window.__pasteCounts = {html: 0, image: 0, file: 0};
  window.__fileResult = null;
  window.__fileFailed = false;
  for (const kind of ['html', 'image']) {
    const el = document.getElementById(kind + '-target');
    el.addEventListener('paste', (ev) => {
      if (ev.isTrusted) window.__pasteCounts[kind] += 1;
      // Intentionally do not preventDefault: Edge must natively insert HTML / DIB image.
    });
  }
  const fileTarget = document.getElementById('file-target');
  fileTarget.addEventListener('paste', (ev) => {
    if (!ev.isTrusted) return; // Reject any non-trusted paste event outright.
    window.__pasteCounts.file += 1;
    // CF_HDROP compatibility: suppress default text/uri-list insertion or file:// navigation,
    // and snapshot File objects synchronously while DataTransfer is alive.
    ev.preventDefault();
    const dt = ev.clipboardData;
    const files = dt ? Array.from(dt.files || []) : [];
    void (async () => {
      try {
        if (files.length !== 1) {
          document.getElementById('file-result').textContent = 'readback file count: ' + String(files.length);
          document.getElementById('file-status').textContent = 'file count mismatch';
          window.__fileResult = {
            fileCount: files.length,
            nameMatches: false,
            sizeMatches: false,
            contentMatches: false,
            rendered: false,
          };
          return;
        }
        const f = files[0];
        const bytes = new Uint8Array(await f.arrayBuffer());
        const nameMatches = f.name === cfg.name;
        const sizeMatches = bytes.length === cfg.bytes.length && f.size === cfg.bytes.length;
        let contentMatches = sizeMatches;
        if (contentMatches) {
          for (let i = 0; i < cfg.bytes.length; i++) {
            if (bytes[i] !== cfg.bytes[i]) { contentMatches = false; break; }
          }
        }
        const out = document.getElementById('file-result');
        while (out.firstChild) out.removeChild(out.firstChild);
        const l1 = document.createElement('div');
        l1.textContent = 'name: ' + f.name;
        const l2 = document.createElement('div');
        l2.textContent = 'size: ' + String(bytes.length) + ' match=' + String(sizeMatches);
        const l3 = document.createElement('div');
        l3.textContent = 'content: ' + new TextDecoder('utf-8', {fatal: false}).decode(bytes);
        out.append(l1, l2, l3);
        const rendered = out.childElementCount === 3
          && l1.textContent === 'name: ' + f.name
          && out.textContent.includes(l3.textContent);
        document.getElementById('file-status').textContent =
          (nameMatches && sizeMatches && contentMatches && rendered) ? 'file readback verified' : 'file readback mismatch';
        window.__fileResult = {
          fileCount: files.length,
          nameMatches: nameMatches,
          sizeMatches: sizeMatches,
          contentMatches: contentMatches,
          rendered: rendered,
        };
      } catch (err) {
        window.__fileFailed = true;
      }
    })();
  });
}""",
            payload_arg,
        ),
        timeout=15,
    )


async def _prepare_target(page, fmt):
    await asyncio.wait_for(
        page.evaluate(
            """(kind) => {
  window.__pasteCounts[kind] = 0;
  if (kind === 'file') { window.__fileResult = null; window.__fileFailed = false; }
  const target = document.getElementById(kind + '-target');
  while (target.firstChild) target.removeChild(target.firstChild);
  document.getElementById(kind + '-status').textContent = 'awaiting trusted paste';
  document.getElementById('browser-report').setAttribute('data-stage', kind);
}""",
            fmt,
        ),
        timeout=10,
    )


async def _js_focused_on_target(page, fmt):
    result = await asyncio.wait_for(
        page.evaluate(
            """(kind) => {
  const target = document.getElementById(kind + '-target');
  return document.hasFocus() === true && document.activeElement === target;
}""",
            fmt,
        ),
        timeout=5,
    )
    return result is True


async def _verify_html_in_page(page):
    info = await asyncio.wait_for(
        page.evaluate(
            """() => {
  try {
    const target = document.getElementById('html-target');
    const ps = Array.from(target.querySelectorAll('p'));
    const p = ps.length === 1 ? ps[0] : null;
    const inner = p && p.firstElementChild ? p.firstElementChild : null;
    const cs = p ? getComputedStyle(p) : null;
    const innerCs = p ? getComputedStyle(inner || p) : null;
    return {
      paragraphCount: ps.length,
      elementTags: Array.from(target.querySelectorAll('*')).map((e) => e.tagName),
      text: String(target.textContent || ''),
      paragraphText: p ? String(p.textContent || '') : '',
      display: cs ? String(cs.display) : '',
      marginTop: cs ? String(cs.marginTop) : '',
      marginBottom: cs ? String(cs.marginBottom) : '',
      fontSize: cs ? String(cs.fontSize) : '',
      fontWeight: innerCs ? String(innerCs.fontWeight) : '',
    };
  } catch (err) {
    return null;
  }
}"""
        ),
        timeout=10,
    )
    if not verify_html_dom(info):
        raise ValueError("html dom mismatch")
    await asyncio.wait_for(
        page.evaluate("() => { document.getElementById('html-status').textContent = 'HTML nodes/style/bold verified'; }"),
        timeout=5,
    )


async def _verify_image_in_page(page):
    pixels_arg = list(DIB_EXPECTED_RGBA)
    info = await asyncio.wait_for(
        page.evaluate(
            """async (expected) => {
  try {
    const target = document.getElementById('image-target');
    const imgs = Array.from(target.querySelectorAll('img'));
    if (imgs.length !== 1) {
      return {imageCount: imgs.length, width: 0, height: 0, pixels: []};
    }
    const img = imgs[0];
    try { await img.decode(); } catch (err) {}
    const w = img.naturalWidth, h = img.naturalHeight;
    if (!img.complete || w !== 2 || h !== 2) {
      return {imageCount: imgs.length, width: w, height: h, pixels: []};
    }
    const canvas = document.createElement('canvas');
    canvas.width = w; canvas.height = h;
    const ctx = canvas.getContext('2d');
    ctx.drawImage(img, 0, 0, w, h);
    const pixels = Array.from(ctx.getImageData(0, 0, w, h).data);
    const ok = pixels.length === expected.length && pixels.every((v, i) => v === expected[i]);
    document.getElementById('image-status').textContent = ok
      ? 'DIB → img canvas 2x2 RGBA verified'
      : 'canvas pixel mismatch';
    return {imageCount: imgs.length, width: w, height: h, pixels: pixels};
  } catch (err) {
    return null;
  }
}""",
            pixels_arg,
        ),
        timeout=15,
    )
    if not verify_image_result(info):
        raise ValueError("image pixels mismatch")


async def _verify_file_in_page(page):
    await asyncio.wait_for(
        page.wait_for_function(
            "() => window.__fileResult !== null || window.__fileFailed === true",
            timeout=10000,
        ),
        timeout=13,
    )
    result = await asyncio.wait_for(
        page.evaluate("() => window.__fileFailed ? null : window.__fileResult"),
        timeout=5,
    )
    if not verify_file_result(result):
        raise ValueError("file readback mismatch")


async def _paste_trusted_key(page, fmt):
    await asyncio.wait_for(page.keyboard.press("Control+v"), timeout=10)
    selector = {
        "html": "() => document.querySelectorAll('#html-target p').length > 0",
        "image": "() => document.querySelectorAll('#image-target img').length > 0",
        "file": None,
    }[fmt]
    if selector is not None:
        await asyncio.wait_for(
            page.wait_for_function(selector, timeout=10000),
            timeout=13,
        )


async def _run_format(fmt, exe_path, work_dir, page, win32, edge_pids, publishers, report, set_stage):
    row = report["formats"][fmt]
    local_stage = f"{fmt}-launch"

    def advance(new_stage):
        nonlocal local_stage
        local_stage = new_stage
        set_stage(new_stage)

    proc = None
    try:
        cwd = Path(work_dir) / f"cwd-{fmt}"
        cwd.mkdir(parents=True, exist_ok=True)
        await _prepare_target(page, fmt)
        advance(f"{fmt}-launch")
        proc = await asyncio.wait_for(
            asyncio.create_subprocess_exec(
                str(exe_path),
                PUBLISH_FLAGS[fmt],
                stdin=asyncio.subprocess.PIPE,
                stdout=asyncio.subprocess.PIPE,
                stderr=asyncio.subprocess.DEVNULL,
                cwd=str(cwd),
                env=dict(os.environ),
            ),
            timeout=15,
        )
        publishers.append(proc)
        if proc.pid in edge_pids or proc.pid == os.getpid():
            raise ValueError("publisher pid collides with protected process")

        advance(f"{fmt}-ready")
        raw = await asyncio.wait_for(proc.stdout.readline(), timeout=25)
        seq = parse_ready_bytes(raw)
        if proc.returncode is not None:
            raise ValueError("publisher exited early")

        advance(f"{fmt}-owner")
        deadline = time.monotonic() + 4.0
        owner_seq_ok = False
        while time.monotonic() < deadline:
            snap = win32.snapshot()
            flags = check_focus_snapshot(
                snap,
                publisher_pid=proc.pid,
                expected_seq=seq,
                edge_pids=edge_pids,
                guard_pid=os.getpid(),
            )
            if flags["owner"] and flags["sequence"] and proc.returncode is None:
                owner_seq_ok = True
                break
            await asyncio.sleep(0.05)
        if not owner_seq_ok:
            raise ValueError("owner or sequence mismatch")
        row["ownerVerified"] = True
        row["sequenceVerified"] = True

        advance(f"{fmt}-focus")
        await asyncio.wait_for(page.bring_to_front(), timeout=6)
        locator = page.locator(f"#{fmt}-target")
        await asyncio.wait_for(locator.click(timeout=10000), timeout=13)
        deadline = time.monotonic() + 5.0
        foreground_ok = False
        while time.monotonic() < deadline:
            if proc.returncode is not None:
                break
            flags = check_focus_snapshot(
                win32.snapshot(),
                publisher_pid=proc.pid,
                expected_seq=seq,
                edge_pids=edge_pids,
                guard_pid=os.getpid(),
            )
            if flags["owner"] and flags["sequence"] and flags["foreground"]:
                if await _js_focused_on_target(page, fmt):
                    foreground_ok = True
                    break
            await asyncio.sleep(0.05)
        if not foreground_ok:
            raise ValueError("Edge foreground/focus not verified")
        # Synchronous final gate immediately before sending keystroke: refuse if anything changed.
        last = check_focus_snapshot(
            win32.snapshot(),
            publisher_pid=proc.pid,
            expected_seq=seq,
            edge_pids=edge_pids,
            guard_pid=os.getpid(),
        )
        if not (last["owner"] and last["sequence"] and last["foreground"] and proc.returncode is None):
            raise ValueError("pre-keyboard gate changed")
        row["foregroundVerified"] = True

        advance(f"{fmt}-paste")
        await _paste_trusted_key(page, fmt)

        advance(f"{fmt}-verify")
        if fmt == "html":
            await _verify_html_in_page(page)
        elif fmt == "image":
            await _verify_image_in_page(page)
        else:
            await _verify_file_in_page(page)
        count = await asyncio.wait_for(
            page.evaluate("(kind) => window.__pasteCounts[kind] || 0", fmt),
            timeout=5,
        )
        if type(count) is not int or count != 1:
            raise ValueError("trusted paste event count mismatch")
        row["pasteEvents"] = count
        row["pasteVerified"] = True

        advance(f"{fmt}-done")
        proc.stdin.write(b"DONE\n")
        await asyncio.wait_for(proc.stdin.drain(), timeout=5)
        _close_proc_pipes(proc)
        rc = await asyncio.wait_for(proc.wait(), timeout=15)
        if rc != 0 or proc.returncode != 0:
            raise ValueError("publisher nonzero exit")
        row["exitZero"] = True
    except BrowserGuestError as exc:
        raise BrowserGuestError(exc.stage) from None
    except BaseException:
        raise BrowserGuestError(local_stage) from None


async def _cleanup_session(publishers, page, context, pw, edge_pid, work_dir, win32):
    all_ok = True
    results = await asyncio.gather(
        *(_stop_publisher(p) for p in publishers),
        return_exceptions=True,
    )
    if any(r is not True for r in results):
        all_ok = False

    for closer in (
        (page.close, 6) if page is not None and not page.is_closed() else None,
        (context.close, 12) if context is not None else None,
        (context.browser.close, 12) if context is not None and context.browser is not None else None,
        (pw.stop, 10) if pw is not None else None,
    ):
        if closer is None:
            continue
        fn, seconds = closer
        try:
            await asyncio.wait_for(fn(), timeout=seconds)
        except BaseException:
            all_ok = False

    if edge_pid and win32 is not None:
        deadline = time.monotonic() + 5.0
        while time.monotonic() < deadline and win32.pid_running(edge_pid):
            await asyncio.sleep(0.1)
        if win32.pid_running(edge_pid):
            await _kill_tree(edge_pid)
            deadline = time.monotonic() + 5.0
            while time.monotonic() < deadline and win32.pid_running(edge_pid):
                await asyncio.sleep(0.1)
        if win32.pid_running(edge_pid):
            all_ok = False

    if work_dir is not None:
        try:
            shutil.rmtree(work_dir, ignore_errors=False)
        except OSError:
            try:
                await asyncio.sleep(0.2)
                shutil.rmtree(work_dir, ignore_errors=True)
            except BaseException:
                pass
    return all_ok


async def _run_guest_async(exe_arg):
    set_stage_current = ["init"]
    try:
        runner_temp_str = validate_guest_env(os.environ)
    except ValueError:
        raise BrowserGuestError("env") from None

    if sys.platform != "win32":
        raise BrowserGuestError("env")

    report_dir = Path(runner_temp_str).resolve() / REPORT_DIR_NAME
    report_path = report_dir / "browser.json"
    png_path = report_dir / "browser.png"
    report = new_report()
    report_dir.mkdir(parents=True, exist_ok=True)
    try:
        png_path.unlink(missing_ok=True)
    except OSError:
        pass

    def set_stage(stage):
        if stage not in SAFE_STAGES:
            stage = "init"
        set_stage_current[0] = stage
        report["stage"] = stage
        report["ok"] = False
        try:
            write_report_atomic(report_path, report)
        except BaseException:
            pass

    write_report_atomic(report_path, report)

    try:
        exe_path = Path(exe_arg).resolve(strict=True)
        if not exe_path.is_file():
            raise ValueError("not a file")
    except BaseException:
        raise BrowserGuestError("init") from None

    work_dir = Path(tempfile.mkdtemp(prefix="paste3000-browser-guest-", dir=str(Path(runner_temp_str).resolve())))
    win32 = None
    pw = None
    context = None
    page = None
    owned_pages = []
    publishers = []
    edge_pid = None

    async def body():
        nonlocal win32, pw, context, page, edge_pid
        set_stage("playwright")
        try:
            from playwright.async_api import async_playwright
        except BaseException:
            raise BrowserGuestError("playwright") from None
        win32 = _Win32Probe()
        pw = await asyncio.wait_for(async_playwright().start(), timeout=20)

        set_stage("edge-launch")
        try:
            browser = await asyncio.wait_for(
                pw.chromium.launch(
                    channel="msedge",
                    headless=False,
                    env={**os.environ, "TEMP": str(work_dir), "TMP": str(work_dir)},
                    args=[
                        "--no-first-run",
                        "--no-default-browser-check",
                        "--disable-background-networking",
                    ],
                    timeout=30000,
                ),
                timeout=40,
            )
            context = await asyncio.wait_for(browser.new_context(
                viewport={"width": 1180, "height": 860}, accept_downloads=False,
                service_workers="block", offline=True,
            ), timeout=12)
        except BaseException:
            raise BrowserGuestError("edge-launch") from None

        context.set_default_timeout(15000)
        external_requests = []

        async def block_external(route):
            try:
                external_requests.append(1)
                await route.abort()
            except BaseException:
                try:
                    await route.abort()
                except BaseException:
                    pass

        set_stage("edge-verify")
        browser = context.browser
        if browser is None:
            raise BrowserGuestError("edge-verify")
        session = None
        try:
            session = await asyncio.wait_for(browser.new_browser_cdp_session(), timeout=10)
            version = await asyncio.wait_for(session.send("Browser.getVersion"), timeout=10)
            product = str(version.get("product", ""))
            ua = str(version.get("userAgent", ""))
            if not (("Edg/" in product or " Edg/" in ua) and "Headless" not in ua):
                raise ValueError("not headed Edge")
            info = await asyncio.wait_for(session.send("SystemInfo.getProcessInfo"), timeout=10)
            b_pids = [
                entry.get("id")
                for entry in info.get("processInfo", [])
                if isinstance(entry, dict) and entry.get("type") == "browser" and _pos_int(entry.get("id"))
            ]
            if len(b_pids) != 1:
                raise ValueError("browser pid ambiguous")
            edge_pid = b_pids[0]
            edge_pids = {edge_pid}
            if os.getpid() in edge_pids:
                raise ValueError("bad edge pid")
        except BaseException:
            raise BrowserGuestError("edge-verify") from None
        finally:
            if session is not None:
                try:
                    await asyncio.wait_for(session.detach(), timeout=5)
                except BaseException:
                    pass
        report["edgeVerified"] = True

        set_stage("page-setup")
        try:
            for pattern in ("http://**", "https://**"):
                await asyncio.wait_for(context.route(pattern, block_external), timeout=10)
            report["networkDisabled"] = True
            if context.pages:
                raise ValueError("unexpected page in isolated context")
            page = await asyncio.wait_for(context.new_page(), timeout=15)
            page.set_default_timeout(15000)
            owned_pages.append(page)
            report["ownedPages"] = len(owned_pages)
            await asyncio.wait_for(page.set_content(STATIC_HTML, wait_until="load", timeout=15000), timeout=20)
            await _setup_page_listeners(page)
        except BaseException:
            raise BrowserGuestError("page-setup") from None

        for fmt in FORMATS:
            await _run_format(
                fmt, exe_path, work_dir, page, win32, edge_pids,
                publishers, report, set_stage,
            )
            pages_now = list(context.pages)
            if (
                len(pages_now) != 1
                or page.is_closed()
                or not any(p is page for p in pages_now)
            ):
                raise BrowserGuestError(f"{fmt}-verify")

        set_stage("report")
        report["externalRequests"] = min(len(external_requests), 10000)
        if external_requests or not report["networkDisabled"]:
            raise BrowserGuestError("report")

        set_stage("screenshot")
        try:
            card = page.locator("#browser-report")
            if not await card.is_visible():
                raise ValueError("report card hidden")
            png_bytes = await asyncio.wait_for(
                card.screenshot(type="png", timeout=10000, animations="disabled"),
                timeout=15,
            )
            if not validate_png_bytes(png_bytes):
                raise ValueError("invalid png")
            _write_bytes_atomic(png_path, png_bytes)
        except BaseException:
            raise BrowserGuestError("screenshot") from None

    failure = None
    try:
        await body()
    except BrowserGuestError as exc:
        failure = exc.stage
    except BaseException:
        failure = set_stage_current[0] if set_stage_current[0] != "pass" else "init"

    set_stage("cleanup")
    cleaned_ok = False
    try:
        cleaned_ok = await asyncio.wait_for(
            _cleanup_session(
                publishers, page, context, pw, edge_pid, work_dir, win32,
            ),
            timeout=90,
        )
    except BaseException:
        cleaned_ok = False
        # Last-resort synchronous terminate plus bounded tree kill for any survivors.
        survivors = [p for p in publishers if p.returncode is None]
        for p in survivors:
            try:
                p.kill()
            except BaseException:
                pass
        if survivors:
            await asyncio.gather(*(_kill_tree(p.pid) for p in survivors), return_exceptions=True)
        for p in publishers:
            _close_proc_pipes(p)

    report["publisherProcessesCleaned"] = sum(
        1 for p in publishers if p.returncode is not None
    )
    report["ownedPages"] = min(len(owned_pages), 8)

    if failure is not None or not cleaned_ok:
        stage = failure if failure is not None else "cleanup"
        report["ok"] = False
        report["stage"] = stage if stage in SAFE_STAGES else "cleanup"
        try:
            png_path.unlink(missing_ok=True)
        except OSError:
            pass
        try:
            write_report_atomic(report_path, report)
        except BaseException:
            pass
        raise BrowserGuestError(report["stage"])

    report["ok"] = True
    report["stage"] = "pass"
    validate_report(report)
    write_report_atomic(report_path, report)


def main(argv=None):
    args = parse_exe_arg(sys.argv[1:] if argv is None else argv)
    if sys.platform != "win32":
        raise BrowserGuestError("env")
    if hasattr(asyncio, "ProactorEventLoopPolicy"):
        try:
            asyncio.set_event_loop_policy(asyncio.ProactorEventLoopPolicy())
        except BaseException:
            pass
    asyncio.run(_run_guest_async(args))
    print("PASS native browser guest Edge verification")


if __name__ == "__main__":
    main()

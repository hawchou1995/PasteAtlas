# Native UI feasibility lab (0.6.0-alpha.2)

Standalone, disposable Slint experiment, not a replacement release. Slint's
desktop royalty-free terms require attribution; the prototype credits Slint.
See https://slint.dev/legal/royalty-free/; verify exact attribution and dependency
notices before distribution. No production data, account, MCP
server, updater, or external service are used. The controlled focus lab registers only its synthetic Ctrl+Shift+F12 hotkey and writes only its fixed fixture into the disposable guest clipboard. The complete
clipboard core is **not** linked: timings and bytes are UI-only lower bounds.

Compare the pinned 0.5 installer in a disposable Windows runner with a synthetic
10,000-entry native UI. Measure process-ready, visible, hidden, reopen, and
search/select events. Show API completion and event-loop tick are not first-paint
or end-to-end hotkey/paste latency. Foreground samples are diagnostic, not
proof of uninterrupted focus or Chinese IME parity. A subsequent milestone
must test a controlled editor-to-panel interaction and extract Tauri-dependent
watcher, focus/paste, dialogs and tray interfaces behind a core service boundary.
HTML rendering, CSS token mapping, accessibility, all provider functions,
signing and cross-platform parity must be tested independently.
No changes to the current installation or 0.5 branch.

The controlled focus test uses a dedicated WinForms editor, verifies the exact foreground HWND and PID before sending a synthetic clipboard paste, and observes explicit activation and restore. It does not test Chinese IME composition or production history.

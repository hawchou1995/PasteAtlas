# Native UI feasibility lab (0.6.0-alpha.1)

Standalone, disposable Slint experiment, not a replacement release. Slint's
desktop royalty-free terms require attribution; the prototype credits Slint.
See https://slint.dev/legal/royalty-free/; verify exact attribution and dependency
notices before distribution. No production data, clipboard, account, MCP
server, global hooks, updater, or external service are used. The complete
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

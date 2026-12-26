# Native Slint guest lab

The existing Tauri application stays the default. This unpublished experiment
runs only on disposable GitHub-hosted Windows runners. It takes one explicit
mode and no database path. It has no profile resolver, resource directory,
settings, account, OCR, sync, MCP, hotkey or paste integration.

## M1 — read-only regression

`--guest-contract` checks the three synthetic sizes (100, 1,000 and 10,000
rows) and 16 query cases per size against the Tauri fixture expectations.
`--guest-ui` checks Slint callbacks and populated client screenshots at three
requested Slint scale factors. The seed writer closes before the read-only
pool opens. SQLite must reject writes and the closed fixture must match its
original bytes. These two modes do not access the clipboard.

## M2 — synthetic plain text only

`--guest-capture` and `--guest-capture-soak` create an exclusive temporary
directory and a new 10,000-row fixture with the unchanged Tauri migrations.
The session borrows the profile exclusively. Reopening a missing file fails.
A message-only HWND writes fixed UTF-16 samples and receives real
WM_CLIPBOARDUPDATE notifications. It reads only a pending, owner- and
sequence-matched value under the clipboard lock. No initial clipboard read,
production data, clipboard dumps or diagnostics containing text are allowed.

Each round sends alpha, beta, alpha and whitespace. Only successful shared
core upserts notify the Slint view. It reads the same allowlisted, redacted
projection as M1. Each round checks two IDs, use counts 2 and 1, three
refreshes and one filtered sample. The listener unregisters and joins before
the pool closes. The next round verifies persistence before clearing the two
synthetic captures. A final reopen verifies the last round before cleanup.

If capture fails, the job stays failed. The failure artifact contains only
`failure.json` with the stage, script line, fixed error categories, optional
exit code and number of validated samples. Raw stdout, stderr, paths and
partial screenshots stay on the runner.

## Measurement limits

The Windows workflow runs five new processes, each with two in-process
restarts. Cold timing starts at Rust main and includes runtime, migration and
fixture setup (also measured separately). Warm timing starts at profile reopen
and includes verification and reset. Ready means listener registration with
an open pool. First frame ends after the initial populated winit redraw has
returned to the loop. It excludes physical display latency. These are process
starts with uncontrolled filesystem caches, not cold boots or hotkey latency.

Each round times ten shared FTS list + count queries on 10,000 rows before
inserting the synthetic events. The last window remains visible with its
listener and pool active for five minutes of process-tree sampling. The
workflow uses an optimized release profile with LTO disabled and 16 codegen
units. Screenshots cover the client area only. Slint render scales do not
establish system DPI, physical keyboard, IME, product memory targets or a
speedup relative to Tauri. No actual user profile is eligible for this test.

Uses Slint 1.19.1. Check licensing and upstream notices before distribution.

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

## M2 — hotkey and test editor

Run the native workflow on the candidate branch. The capture harness starts
`--guest-interaction` before sampling the original capture modes. Five new
`--guest-existing` children inherit the fresh fixture folder as their working
directory. Each opens the 10,000-item database read-only three times. The
parent has no open pool while children run and compares the closed file bytes
after each child. Their first timings start at Rust main. The next two start
at reopen. Normal and extra-path CLI invocations cannot select a user profile.

On the same isolated desktop, one native EDIT and one Slint panel have
separate top-level windows in the same test process. A fixed Ctrl+Shift+F8
chord is delivered via SendInput only from the foreground test editor.
WM_HOTKEY receipt, visible focused panel, Slint pointer selection, saved ID,
content hash, editor focus restoration and WM_PASTE replacement with intact
prefix and suffix are checked 30 times. Wake timing starts before the synthetic
chord and ends after redraw and foreground checks. Paste timing includes
selection, lookup, restoration and readback. The first cycle also probes
stale sequences, wrong focus and synthetic IME composition messages.
The context flag does not establish actual typing with an installed IME.

A dedicated WM_PASTE handler validates four additional system clipboard
formats (CF_HTML, RTF, CF_DIB and CF_HDROP). HTML and RTF plain fallbacks go
through the real EDIT as well. This checks transport and parsing of known
samples. The resident test below adds separate cross-process and rendering checks.
Only sanitized metrics and test-window client screenshots leave the runner.

## M2 resident lab (alpha.20)

In the disposable Windows workflow, --guest-resident starts one private EDIT
child and records its top-level HWND, control and PID. The fixed chord reaches
a dedicated RegisterHotKey thread. Only its Slint callback opens the panel.
The harness initiates the chord and dispatches a row click after a redraw.
The selection callback validates the row, restores child focus, waits for the
OS writeback notification and sends WM_PASTE directly to the verified EDIT.
Each of 30 receipts checks the complete document. Copying the last value from
the external editor again must increment use_count even after 30 suppressed
writes. No arbitrary editor or clipboard payload is accepted.

The guest-only publishers hand fixed fixtures to Edge (HTML style, image
pixels, file bytes) and RichEdit (RTF text and bold selection). These checks
exercise real receivers separately from the Slint selection loop. The IME
probe reports its own status. Only observed preedit, candidate, commit and
restoration qualify, and a missing engine is recorded separately.

The paired-guest job runs two standalone release builds on the same VM in
randomized order. Both show two summaries via the same read-only 10k fixture,
notification registration and FTS code. Each has five fresh starts and ten
in-process reopens. Slint ends first-frame timing after winit redraw, WebView2
after a two-animation-frame layout signal. The final populated window is
visible for five minutes per host. CPU deltas cover sampled process identities.
Working sets include shared pages. These are isolated UI costs, separate from
resident interaction and the full Tauri installer tests. Production profiles,
OCR, sync, plugins and third-party account access are outside this benchmark.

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

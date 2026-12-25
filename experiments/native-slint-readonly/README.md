# Native read-only history integration lab

Candidate milestone only; not a release, installer, watcher or substitute for
the full existing Tauri desktop application. Runs only on GitHub-hosted
Windows runners. No arbitrary database path, production settings, clipboard,
hotkey, external services, WebView or account access.

The experimental process creates a private throwaway synthetic database
(100, 1,000, 10,000 rows), using the existing migrations, closes the seed
writer, then opens the same private file read-only (no creation, query_only
enabled). It shares the existing SQLx history / group reads and text-summary
redaction policy. The host retains its authorization and UI enrichment. Only
explicit allowed summary and metadata fields can reach Slint; no raw row or
full HTML/RTF source is bound to the UI. This is plain-text summary preview
only, not full-fidelity rich preview.

The deterministic fixture parity test uses the same cases and independent
expected results in the original Tauri host. The native guest additionally
checks SQLite write refusal, unchanged fixture file bytes, actual Slint
callbacks, populated window screenshots, requested Slint render scale and
lack of WebView descendants/modules. Scale overrides are not OS DPI or
physical keyboard/IME testing. Debug-build UI lab measurements are not
production startup/idle benchmarks.

Uses Slint 1.19.1, with attribution shown in the UI. Verify licensing and
upstream notices before any distribution. No copied game assets.

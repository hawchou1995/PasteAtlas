# Native 0.6 convergence roadmap

Decision (2026-12-25): first finish and verify 0.5.2 Tauri maintenance;
complete the 0.6 official OCR plugin features; extract one Rust business core
and attach the native Slint UI; publish only after feature equivalence.
The 0.6.0-alpha.1/alpha.2 native feasibility branch is not a substitute for the
full application. The already verified 0.5.x installers remain a rollback
route. Preserve the application identifier, existing data layout and database
schema; never reset real history during an upgrade.

## Gates

1. **Stable baseline**: pin 0.5.2 exact CI/installer, retain all history and settings.
   Native window eligibility/minimize/reopen passed; file OCR input/format tests
   passed. Real device acceptance is separate from CI.
2. **Business completion**: finish official local/cloud OCR plugin registration,
   genuine optional Paddle model pack install/remove (only verified runtime and
   models), explicit credentials and per-image consent, regeneration and prior
   result preservation. Existing OCR/AI/MCP/sync limitations must be tracked,
   not silently expanded or called complete. Cloud provider protocol fixtures
   are not real account tests. Baseline current 0.6 development UI is Tauri.
3. **Extract core, no duplicated implementation**:
   - Start with pure data types, content detection, privacy filtering, regex,
     theme token validation, persistence queries and OCR result/geometry types.
     Keep SQLite migrations byte-identical and test fixture DBs with existing
     schema. Keep the production app compiling after each move.
   - Introduce path and resource stores from explicit app-owned paths (not
     WebView), and a typed event interface. Split settings persistence from
     app/window integration and preserve atomic writes, backup and MCP revocation.
   - Split watcher lifecycle and native clipboard/hotkey/tray/foreground
     actions from Tauri event emission. Tauri uses the same core through a thin
     adapter; Slint implements the same service boundary directly.
   - Keep network consent/dialog/UI, update signing, and credential handling
     outside pure request parsing. OCR workers are one-shot and optional.
4. **Native frontend**: port clipboard main panel and settings with the same
   behavior, not a big-bang recreation. Feature checklist: history/timestamps
   and ordering, FTS/pagination, grouping/regex, pin/favorite, search/hotkey,
   text/path/HTML/RTF/image/file previews and exact original paste, keyboard
   navigation, context/drag actions, OCR/AI/MCP/plugin settings, custom theme
   tokens, backup/sync, About/update, tray/startup, accessibility, DPI and
   Chinese IME. UI approximations such as HTML layout must be explicitly tested;
   preserve original markup for paste, do not execute embedded scripts or
   automatically fetch remote content. Native rendering must not launch a
   browser engine; if HTML fidelity needs a compromise, report it rather than
   silently dropping it.
5. **Gate publication**: run existing tests from the shared core and equivalent
   native UI interaction tests. Test an upgrade on a copy of synthetic 0.5.2
   history/settings, not the user's actual clipboard; verify exact retained
   items/favorites/groups/regex/backup/permissions. Windows x64 first, macOS
   x64/arm64 after native platform checks. Linux is a later platform adapter,
   not implied by Slint building a window. Do not claim release or auto-updater
   without valid signed artifacts and acceptance.

## Measurement

Same disposable Windows guest, same synthetic datasets, randomized repeated
cold/warm order. Attribute all application descendant processes (including
OCR worker) and distinguish private bytes from working set. Measure startup to
watcher ready, pre-open and hidden steady state, first and repeated populated
hotkey open to actually rendered UI, foreground and paste to dedicated
synthetic editor, search/de-dup/SQLite, OCR latency/peak memory, installed EXE
and actual NSIS size; optional worker/model packs account separately. Use
baseline 0.5.2 and full native feature-equivalent candidate. Native lab success
establishes feasibility only (UI-only, controlled editor); no claimed full-app
speed multiplier. User targets are <=20 MiB resident private memory, <=500 ms
cold start, <=100 ms hotkey, <=8 MB base installer, but not guarantees.
If data shows a target isn't feasible without losing functionality, report the
tradeoff and compare alternate renderer/idle resource strategies.

## License and architecture

Slint royalty-free desktop terms and exact attribution requirements must be
met (or an alternative license/kit explicitly selected). Keep project source
license and all upstream notices intact. No proprietary game assets, no copied
Snow Shot GPL-side app code, and no arbitrary third-party plugin execution.
The approved official Paddle worker is Apache-2.0 with its own pinned engine,
assets, dependency notices and optional, verifiable package. Only locally
selected input or explicitly confirmed single-image cloud OCR; no silent
fallback or account provisioning.

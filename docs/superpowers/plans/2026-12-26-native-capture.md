# Paste3000 alpha.18 — native capture in an isolated Windows guest

## Global Constraints

The first M2 slice exercises synthetic plain text only. Tauri remains the default application. No install, real profile, caller-selected path, clipboard history import, release, fallback, or automatic startup. M1 remains read-only. The opt-in capture lab requires an interactive GitHub-hosted Windows runner and creates an exclusive disposable fixture. Keep all released migrations unchanged.

## Design

- Keep production pool replacement and authorization in the host. Extract the existing SQLx upsert to paste-core with a borrowed input. The guest owns a single pool, closes it before re-opening the same controlled file and never uses a production path resolver. No images, resources, settings, OCR, sync or MCP adapters are initialized.
- Observe real WM_CLIPBOARDUPDATE notifications on a dedicated Win32 window. Accept only the synthetic writer's outstanding request. Drop blank and synthetic sensitive input. Dispatch the committed ID and deduplication flag to the Slint list, using the M1 projection and redaction. Remove the listener, join and close before restarting.
- Keep the read-only contract and three scale screenshots. On the same Windows runner measure five fresh processes and two in-process restarts per process. Record first populated frame, listener ready time, 10k FTS list + count samples, a five-minute process-tree trace and one actual capture screenshot. Report timing boundaries and failures explicitly.

## Implementation and verification

1. Add failing SQLite and event tests for insert, duplicate identity, missing/closed DB, rejected text and refresh after commit. Extract the shared writer and run default and SQLite-enabled core tests.
2. Integrate the isolated listener and Slint session. Exercise actual guest-only notifications and re-open the persisted result after teardown. Reject extra CLI paths.
3. Synchronize candidate versions, lockfiles and changelogs. Run independent review and tests. Push only the feature branch. Verify native and full Tauri CI with storage recovery on the identical commit.
4. Inspect guest-only screenshots, artifacts, resource metrics and the exact revision before reporting. Focus, global hotkeys, paste, IME, cross-host comparisons and release qualification remain later work.

## Review Focus

Check caller-owned pool and SQL parity (including category fallback), exclusivity and fail-closed paths, clipboard owner and sequence checks before reading, no raw payload export, ordering of event and commit, fixture continuity and listener disposal. Verify evidence distinguishes debug guest timings from release performance.

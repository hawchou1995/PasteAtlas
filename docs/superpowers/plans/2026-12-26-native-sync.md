# Paste3000 0.6 native and sync implementation plan

**Goal** Continue the alpha.20 guest acceptance and provide opt-in incremental encrypted text exchange, without Baidu Netdisk.

**Architecture** Keep Tauri as default. Keep Slint in an isolated synthetic profile. Extract the device and replay rules into paste3000-core. Network clients, OS authorization and credential lifetimes stay in Rust adapters. Preserve the v1 manual snapshot path. New immutable encrypted objects are keyed by device and sequence. Devices opt in by ID. Distinct writers have independent streams. Accept only explicitly approved safe text, deduplicate on import, keep concurrent additions, stop on divergent writes at the same identity. Never export history in bulk or delete another device's objects. Session credentials are not persisted. Persist pending work and cursors atomically in an encrypted sidecar under the selected profile. Suspend on stop or storage change.

**Tech Stack** Rust, SQLx, Tauri 2, Slint, React, existing authenticated encryption libraries and TLS clients.

**Spec** [Native convergence](../../native-convergence-roadmap.md), [snapshot policy](../../encrypted-sync.md) and the approved alpha.21 through alpha.25 sequence. The explicit exclusion of Baidu Netdisk leaves Baidu OCR untouched.

## Global constraints

Use one integration branch off 60e6a30. Divide independent files between international WorkBuddy agents, with at most eight active workers. Keep old migrations, application ID, data locations and default host. No real user clipboard, storage, provider credentials, live accounts, install, release or merge. Desktop interaction runs with synthetic data only in disposable Windows guests. No remote side effects in local tests. Require consent for transfer, do not print secrets or text. Keep verification artifacts free of paths and credentials.

## Review focus

- Verify strict updater ownership and unchanged signature enforcement. Distinguish internal compatibility names from public links.
- Keep the first hotkey measurement, 30 full paste receipts, stale selection cancellation and release checks. Account for any warmup separately.
- Prove replay idempotence, device isolation, authenticated payload binding, no silent overwrite on collision and recovery after interruption. Verify transport boundaries using synthetic protocol tests. Separate provider account checks from fixture results.
- Keep sign-in and refresh tokens in memory, validate OAuth state, limit scope to application data and make disconnect explicit.
- Test actual settings and service integration, plus old data upgrade, storage outage, fallback and rollback. Preserve privacy boundaries of OCR, AI and MCP.

## Sequence

1. alpha.21 — Add failing release URL and resident lifecycle tests. Update the signed release generator, updater and public links. Remove Netdisk scaffolding, keep OCR. Measure the first and subsequent wakes. Check each contract.
2. alpha.22 — Test two devices, divergent identity, replay, queue persistence, stop/restart and authentication. Implement an encrypted incremental journal using shared Rust policy. Preserve the manual file format.
3. alpha.23 — Test HTTPS request construction, bounded download, conditional create, collisions and retries. Implement WebDAV and S3-compatible adapters and explicitly enabled scheduled exchange.
4. alpha.24 — Test state, callback, scope, expiry and refresh. Implement desktop Google Drive consent, appDataFolder use and disconnect. No Netdisk.
5. alpha.25 — Connect settings and the shared services in their authorized hosts. Run isolated acceptance for native lifecycle and settings plus previous regressions. Tag limitations and external-account work separately.
6. Independent review and test-runner. Commit feature changes only, verify both workflows and six evidence archives against the final SHA. Recompute timing, render an offline HTML report and update only the Paste3000 Wiki page.

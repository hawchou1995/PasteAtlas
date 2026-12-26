# Changelog

## [0.6.0-alpha.21] - Candidate

- Use the Paste3000 repository for support and signed updates. Remove the inactive Netdisk option and keep Baidu OCR. Measure startup and repeated hotkeys in one native guest event loop.

## [0.6.0-alpha.20] - Candidate

- Route resident global hotkeys to Slint and verify cross-process focus, exact paste and self-write suppression in the Windows guest. Add rich target checks, installed IME evidence and a paired Tauri/WebView2 benchmark. The shipped Tauri entry point is unchanged.

## [0.6.0-alpha.19] - Candidate

- Exercise global hotkey activation, focus restoration and exact Unicode paste into a dedicated Windows guest editor. Verify synthetic HTML, RTF, bitmap and file transfers and measure startup with an existing history. Tauri remains the default host.

## [0.6.0-alpha.18] - Candidate

- Share capture insertion and duplicate handling with the default Tauri host. The opt-in Slint lab exercises synthetic Windows clipboard notifications, list refresh and restart on a private guest fixture. No production native capture or paste is enabled.

## [0.6.0-alpha.17] - Candidate

- Add an isolated, guest-only native Slint read-only history slice using the shared SQLite queries and existing list-summary mask, with synthetic fixtures only. The default Tauri application remains unchanged in behavior. Not a native replacement release.

## [0.6.0-alpha.16] - Candidate

- Share the existing SQLite group list and max-sort-order read execution on the caller-owned pool, retaining SQL, projection, timestamp codec, order, error contexts and all write paths.

## [0.6.0-alpha.15] - Candidate

- Share the four existing SQLite favorite, pin and group-assignment metadata writes on the caller-owned pool without changing SQL, return values, missing-row semantics, foreign key errors, timestamps or host authorization.

## [0.6.0-alpha.14] - Candidate

- Share internal typed SQLite history list/count/list-by-ID read execution on a caller-owned pool, without changing the existing query, schema, timestamp codec, write paths or host privacy boundary.

## [0.6.0-alpha.13] - Candidate

- Extract the unchanged internal history query request and bound SQLite list/count/single-row builders into the shared Rust core. Preserve the existing data schema, filtering, projection, ordering, paging, Tauri executor and privacy redaction.

## [0.6.0-alpha.12] - Candidate

- Fail closed when the configured data folder or storage manifest cannot be opened or validated; preserve the configured pointer and show a native startup error instead of opening empty default history. Read-only early elevation uses the same validation.

## [0.3.2] - Candidate

- Manual update checks always refresh the signed release feed instead of displaying stale cached releases.

## [0.3.1] - Candidate

- Unify the About page update entry, schedule, status and last check time.

## [0.3.0] - Candidate

- Main-panel regex rule access and group-linked rule creation.
- Explicit, bounded AI text actions using user-supplied OpenAI-compatible API configuration; local, optional MCP handoff.
- About-page signed update checks and optional periodic checking, reviewed multi-platform release workflow.
- No automatic exposure of clipboard history; signing keys required for the stable updater.

## PasteAtlas 0.2.0 (2026-12-24)

- Local ordered regex category rules, safe preview and disabled-rule validation.
- Redundant HTML classification and opt-in, reversible repair of existing history.
- Lazy window routes, shared async lifecycle timers, and deduplication before regex matching.
- Version synchronization and a route bundle regression gate.


## [1.1.0](https://github.com/EcoPasteHub/EcoPaste/compare/v1.0.0...v1.1.0) (2026-07-22)

### ✨ Features

* add image save context menu ([#1353](https://github.com/EcoPasteHub/EcoPaste/issues/1353)) ([746cc05](https://github.com/EcoPasteHub/EcoPaste/commit/746cc0558d656ddb694c47c81a46549b89139c79))
* add nightly update channel support ([#1350](https://github.com/EcoPasteHub/EcoPaste/issues/1350)) ([9544725](https://github.com/EcoPasteHub/EcoPaste/commit/95447258f9e443d5285d46b775c7279d3d14fddc))

### 🐛 Bug Fixes

* correct timezone offset for legacy data import ([#1338](https://github.com/EcoPasteHub/EcoPaste/issues/1338)) ([d6ea9ed](https://github.com/EcoPasteHub/EcoPaste/commit/d6ea9ed4d1ce6af99673a53a3c1ed78068f83d53))
* deduplicate Windows autostart entries ([#1355](https://github.com/EcoPasteHub/EcoPaste/issues/1355)) ([0d87458](https://github.com/EcoPasteHub/EcoPaste/commit/0d87458b70323da27456cfaa16b51dcde9ea220e))
* prevent app freezes that may cause history loss ([#1342](https://github.com/EcoPasteHub/EcoPaste/issues/1342)) ([7a75196](https://github.com/EcoPasteHub/EcoPaste/commit/7a75196e90f4a4abfb49d9f84c591d80c735a468))
* quote windows autostart paths ([#1369](https://github.com/EcoPasteHub/EcoPaste/issues/1369)) ([d9d718e](https://github.com/EcoPasteHub/EcoPaste/commit/d9d718e456173e62f112ebd96609c049a331a1e8))
* retry Windows clipboard reads for screenshot capture ([#1367](https://github.com/EcoPasteHub/EcoPaste/issues/1367)) ([e6f7e80](https://github.com/EcoPasteHub/EcoPaste/commit/e6f7e80e83ae18681a976929d710d99119168866))
* show logo for clipboard items without source app ([#1370](https://github.com/EcoPasteHub/EcoPaste/issues/1370)) ([ad9eee0](https://github.com/EcoPasteHub/EcoPaste/commit/ad9eee0f1b7e3abe6546d4b3ac0fc8d4899bd5cb))
* skip invalid legacy import rows ([#1326](https://github.com/EcoPasteHub/EcoPaste/issues/1326)) ([c0f2d58](https://github.com/EcoPasteHub/EcoPaste/commit/c0f2d587677ab51f9c707f1e50fda6a83ce78a3e))
* update beta preference copy ([#1329](https://github.com/EcoPasteHub/EcoPaste/issues/1329)) ([185bb25](https://github.com/EcoPasteHub/EcoPaste/commit/185bb2520e8ce90da8246c0c73b1ce87e54403e5))

## [1.0.0](https://github.com/EcoPasteHub/EcoPaste/compare/v0.6.0-beta.3...v1.0.0) (2026-07-03)

This is a fully refactored version of EcoPaste. The app is lighter, faster, and more stable overall.

### ✨ Features

- EcoPaste can now open on Windows without taking focus from other windows.
- Added a Windows Win+V toggle, so EcoPaste can replace the system clipboard panel.
- Added first-run onboarding for permissions, shortcuts, ignored apps, and legacy data import.
- Added source app detection and ignored apps, so you can control which apps are excluded from clipboard history.
- Added capture preferences for saved content types, size limits, and priority.
- Added sensitive content protection to automatically skip high-risk content such as private keys, tokens, AWS keys, and JWTs.
- Added full content preview for text, image, and file records.
- Added drag-out support for dragging text, rich text, images, and file records into external apps.
- Added deletion protection for favorites and pinned items.
- Added preference search and preference reset.
- Backup import and export now support encrypted backups and merge import.
- Added a Windows administrator launch setting.
- Moved software updates into a dedicated window for checking, downloading, and installing new versions.
- More new features are ready for you to download, try, and explore.

### 🐛 Bug Fixes

- Fixed autostart not working when EcoPaste runs as administrator on Windows.

### ⚡️ Performance

- Clipboard monitoring, search, list rendering, and content preview are faster and more stable.
- App startup, everyday usage, and background resource usage have been further optimized.
- Image thumbnails, app icons, and file icons now load more efficiently.
- Added lightweight mode to reduce background refresh work and memory usage after the window is hidden.

### ⚠️ Upgrade Notice

- This refactored version only supports macOS and Windows.
- This version supports migrating history data from the legacy app during first-run onboarding.

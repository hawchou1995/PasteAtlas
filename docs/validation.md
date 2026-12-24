# 0.1.0 validation — 2026-12-24

Verified on Windows development machine using a pinned upstream checkout:
- pnpm install --frozen-lockfile --ignore-scripts: PASS.
- pnpm tsc and pnpm build (including generated Tauri icons): PASS.
- pnpm test:theme: PASS; twelve body/secondary/selected/action contrast pairs, minimum 5.81:1.
- Actual React UI in isolated headless Chromium, 360×600: both light/dark render with synthetic clipboard data. Entering a two-character Chinese term (物料) filters the mocked data to one match; clearing restores six entries. No JavaScript page errors in the test. Screenshots under docs/screenshots/.
- No OS clipboard access in browser fixture. It is NOT a native or Rust backend acceptance test.
- Cargo tests and Tauri Windows NSIS build are provided in GitHub Actions. Native build, Win11 source app focus/paste, macOS real-machine, clipboard capture privacy and update behavior must be separately verified before a stable release. Linux is outside the current Windows/macOS baseline.

No automatic upstream updater, original app data scanning, or paid unlock mechanism. Check inherited asset protocol scope/CSP and sensitive capture with fake data before broader deployment. Preserve upstream license and notices.

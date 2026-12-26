# Paste3000 alpha.20 resident host implementation plan

> **For agentic workers:** Use superpowers:executing-plans. Check each contract against the exact candidate before reporting it.

**Goal:** Exercise a resident Slint callback, real cross-process focus and paste, rich targets, installed input methods and paired costs on disposable Windows.

**Architecture:** Keep the opt-in native experiment separate from the product. A dedicated message thread delivers global hotkeys to the UI loop. A bounded notification channel separates known writes from synthetic copies by a spawned editor. Both UI benchmarks consume the same closed 10,000-row fixture sequentially.

**Tech Stack:** Rust 1.96, Win32, Slint 1.19.1, SQLx, Tauri 2 with WebView2, PowerShell and Playwright.

**Spec:** [Native convergence roadmap](../../native-convergence-roadmap.md) and the approved M2 follow-up to [alpha.19](2026-12-26-native-paste.md).

## Global Constraints

Only the GitHub-hosted Windows guest may use windows, input, or the clipboard. All payloads are fixed and synthetic. No profile argument, real storage, unrestricted target, automatic enablement, migration edits or release. Keep Tauri as the default. Upload only bounded metrics and verified guest images.

## Review Focus

- Target changes between shortcut receipt and selection must cancel delivery.
- A fresh external copy of identical bytes must remain eligible after own-write suppression.
- A missing or late OS notification must fail the test.
- Plain fallback and simulated composition must never count as rich rendering or an installed IME.
- Measure both process trees including WebView2, check unchanged history and label timing boundaries.

## Implementation and verification

1. [ ] Add negative tests in guest_clipboard and guest_formats. Run cargo test --locked --manifest-path experiments/native-slint-readonly/Cargo.toml. Implement source classification, exact owner and sequence checks, and formatted fixtures. Re-run those tests.
2. [ ] Connect guest_hotkey::NativeHotkey::start to the Slint event loop. Run 30 hidden cycles against a private editor child. Check one extra activation with an intervening foreground window and reject its stale selection. Assert receipts, focus, document, writeback notifications, a subsequent external copy, stored use counts and unregister/restart.
3. [ ] Exercise HTML, bitmap and file paste in Edge and RTF in RichEdit. Verify installed IME composition, candidate and commit separately and retain an explicit unsupported result when unavailable. Run pure contract tests before Windows interaction.
4. [ ] Test paired benchmark evidence rejection. Collect five new processes, ten in-process window reopens and five minutes per host, plus FTS and process-tree data. Keep existing capture and installer recovery tests. Update candidate versions and both changelogs.
5. [ ] Run independent review and offline tests. Verify the two workflows and artifacts against one feature commit. Recompute measurements, inspect screenshots, check the offline report and update the project note.

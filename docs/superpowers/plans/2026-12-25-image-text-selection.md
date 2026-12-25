# Image text selection and annotation implementation plan

**Goal:** Add an explicit, focusable image preview mode for selecting OCR text over the unmodified image and creating independent highlights, straight lines and wavy underlines.

**Architecture:** Put geometry, grapheme-range selection and annotation data in `paste3000-core`, shared by Tauri and future Slint. The existing hover preview remains click-through and non-focusable. An explicit image card action opens the bounded interactive viewer. The source image is read-only, annotations are separate, and only local OCR is automatic when enabled.

**Global constraints:** Never upload without explicit consent; sensitive, missing, stale, or filtered items fail closed; preserve source hash, annotation undo/clear, actual OCR precision and user-selected copying. No UI automation on the live user computer. Alpha.5 is a candidate only, not a release.

## 1. Geometry and selection core
- [ ] Create `crates/paste-core/tests/image_text_contract.rs` first: validate finite rectangles with positive sizes and source bounds; check exact roundtrip source-to-view after contain and scale/pan, CJK/combining/emoji selection, per-span reading order, empty selection, selection clipping, invalid index and invalid OCR geometry rejection.
- [ ] Add `crates/paste-core/src/image_text.rs`: `PixelRect`, `GeometryPrecision`, `TextSpan`, `ImageTransform`, `TextSelection`, `AnnotationStyle`, `Annotation`. Use Unicode grapheme clusters; line interpolation is explicitly estimated, not exact; optional renderer-measured glyph advances must be positive and match grapheme count. Use bounded input sizes; no clipboard or file access here.
- [ ] Run standalone locked cargo test in CI; compare existing tests and lockfile diffs. Add pure transforms and annotation tests to ensure source unchanged and undo independent of image.

## 2. Source-bound image selection service
- [ ] Reuse existing OCR privacy and image validation in `src-tauri/src/ocr.rs`; test selected content hash and item identity, stale result rejection, delete and switch cancellation, no remote fallback. Explicit saved-image request only, capped length and geometry, line vs word precision preserved. Read-only geometry response; no clipboard scanning or background call from the view.
- [ ] Register typed IPC in existing command structure; keep old OCR text cache on failure. Cover data race, empty OCR, unsupported provider, oversized coordinates and sensitivity filter with contract tests.

## 3. Bounded interactive image viewer
- [ ] Leave `src-tauri/src/window/preview.rs` hover preview behavior alone; open a separate bounded interactive preview from selected image card. Use shared core geometry; render selectable text at source coordinates, scale and DPI remain correct. Pointer drag and keyboard copy select only current preview; highlight, straight and wavy underlines in non-destructive overlay, undo/clear. Renderer measure glyph advances, clearly flag line-estimated precision. Test keyboard focus, switching item, failed OCR, pasting only after explicit copy, resize/zoom and clipping.
- [ ] Reuse same service and geometry for Slint parity; avoid a second full screenshot tool. No automatic annotation export. If explicitly exporting flattened annotated image, create separate file rather than overwrite source.

## 4. QA and review
- [ ] Verify pure core tests, app regression, DPI and geometry interactions in disposable guest, source image hash before/after, exact copy strings, undo/clear, idle and visible resource metrics. Review diff and simplify where measured, preserve existing behavior and database. Report actual capabilities and pending platform/precision gaps in HTML. Bump candidate version and publish only after user-approved acceptance gates.

# Paste3000 native offline PP-OCRv6 worker (proof of concept)

Separate optional component, not the main app and not yet shipped. It uses the
Apache-2.0 [simd-paddle-ocr-rs](https://github.com/mg-chao/simd-paddle-ocr-rs/tree/3a9d9215c132d5a9f9a0232e7f8fec659e7dd5a3)
source at the Snow Apps pinned submodule revision and its exact nightly toolchain.
No Snow Shot GPL bridge or executable code is reused. CPU only initially:
no ONNX Runtime, Python, WebView2, GPU shader toolchain or background service.

## Assets and licensing

[Snow Shot's asset manifest at commit 7413717f](https://github.com/mg-chao/snow-apps/blob/7413717f19ddbb6a69e355794f07251f147b683b/snow_shot/packaging/snow-shot-ocr-asset-manifest.json)
supplies exact file names, byte sizes, SHA-256 values and download URLs in
`models.json`. The publisher's
[third-party notices](https://github.com/mg-chao/snow-apps/blob/7413717f19ddbb6a69e355794f07251f147b683b/snow_shot/THIRD_PARTY_NOTICES.md)
identify all three V6 bundles and dictionaries as PaddleOCR Apache-2.0 assets.
The upstream engine's LICENSE, NOTICE and component notices are retained under
`notices/`. A binary release must also collect notices for the resolved Cargo
dependency closure and retain model attribution. The separately published model
files were **not downloaded or independently hash-verified in this worktree**.
The ModelScope URLs contain mutable refs; the compiled hashes/lengths, not the
URL alone, are the trust boundary. Reject any changed/missing file. No automatic
fallback to another bundle.

| preset | asset total (approximate decimal MB; not working RAM) |
| --- | ---: |
| tiny | 6.35 |
| small (recommended initial high-accuracy default) | 31.24 |
| medium | 138.82 |

One process per request; OCR model parsing/compilation and inference may allocate
substantially more than the above. Peak working set, cold/warm latency and text
recognition CER are unmeasured. CPU threads capped at 4. The input is limited to
4096 pixels per side and 12 megapixels. Engine result bytes capped at 512 KiB.
Measure all three presets in isolated CI before recommending defaults. Medium
is opt-in; do not ship or load models with the ordinary app installer. Since
each request ends its process, no model resources stay resident between uses.

## Host/worker protocol v1

Install the release worker binary inside an app-owned, non-shared plugin folder,
and place verified bundle files under the adjacent `models/tiny`,
`models/small` or `models/medium` directory. No runtime network access. The
worker only accepts exactly one command argument (the preset enum) and the
model paths are fixed relative to its current executable. No arbitrary input
or output path argument, no account access, no clipboard access, no endpoint.
Reject linked/reparse assets. Model parsing uses the exact bytes hashed in the
worker, eliminating a verify-then-reopen race.

The app starts `paste3000-ocr-paddle.exe small` with an explicit full trusted
worker path, hidden/no console on Windows, piped stdin/stdout/stderr. Write one
already-selected, app-sanitized PNG (maximum 12 MiB) to stdin and close the pipe.
No shell or caller-supplied executable/args. The process exits after one request.
On success stdout contains one UTF-8 JSON object and LF:

```json
{"version":1,"text":"sample","width":640,"height":480,"words":[{"text":"sample","x":20,"y":30,"width":95,"height":19,"confidence":0.98}]}
```

Each `words` entry is one **text line box**, not a per-word segmentation, and
the box is axis aligned and clipped to original pixels. Only finite geometries
are returned; recognition confidence <0.5 is filtered. The text is untrusted:
the host must apply its sensitive-text filter, validate the JSON schema,
coordinates, bounds, dimensions/byte counts, and re-check the selected source
hash/settings after the response. For a file or saved image, make the exact
same consent/revalidation decisions as existing OCR. Do not log raw stdout or
stderr. On errors, exit 1, no success JSON, generic diagnostic. Host owns a
bounded timeout (e.g. 90s initial experimental cap), cancellation/kill/wait,
single-flight queue, capped stdout (524289 bytes including LF), capped stderr,
and any platform process memory restrictions. If no safe model is present,
offer explicit install rather than silently using a remote service.

The app owns plugin lifecycle and must use an embedded trusted manifest to
stage/download only the explicit selected assets with bounded streaming,
verification, and atomic publish, never execute a downloaded model. Delete
only selected plugin-owned model/worker files upon explicit uninstall after
in-flight requests have exited. This source crate alone is not the plugin
manager, and no installation UI or automatic downloads are implemented here.

## Isolated CI recipe (no user-host execution)

On the disposable GitHub-hosted Windows x64 guest, using the repo checkout:

```powershell
cd integrations/ocr-paddle
rustup toolchain install nightly-2026-09-08 --profile minimal
cargo +nightly-2026-09-08 generate-lockfile
cargo +nightly-2026-09-08 test --locked
cargo +nightly-2026-09-08 build --release --locked
cargo +nightly-2026-09-08 tree --locked
```

The lockfile is not yet generated in this worktree (no Rust installed on the
office machine); CI must capture it and the dependency graph and pin it before
release. Unit tests use synthetic images, no network during execution and no
model downloads. A successful build is **not** proof of model compatibility:
verify the actual tiny/small/medium files separately in a disposable runner,
then run one synthetic bilingual screenshot fixture through each worker with
same text, confidence, boxes and pixel dimensions checked. Capture peak
process private/working-set bytes, timings and CER. Test missing/modified
model, unsupported input format, overlong stdin, malformed PNG, timeout and
cancellation; test output suppression and exact one-request process exit.
Close model/runtime/manifest verification before integration into a production
candidate. No physical PC changes.

Current validation: source pin and upstream manifest/notice reviewed; no Rust
build or actual model inference performed locally.

### Small pack source available without ModelScope access

The public official Snow Shot 1.9.6 portable release is an alternative source
for the exact three pinned small model files under
`bin/assets/ocr/models/ppocrv6-small-463ea9f/` in its release manifest:
https://github.com/mg-chao/snow-shot/releases/download/v1.9.6_snow-shot/snow-shot-1.9.6-windows-x64-portable.manifest.json

The guest script downloads the release ZIP only inside GitHub-hosted Windows
CI (80,341,848 bytes, SHA-256
`f04d75befb98c6fb93eb902c0a57fad1871518d38fd976fe73d22b57e10bac56`),
verifies the whole archive, reads only the three model entries and rechecks
their individual pinned sizes and SHA-256 hashes. No Snow Shot binary or
unrelated member is extracted or executed. CI does not build or claim a
verified tiny pack while the original ModelScope route is unavailable.

### CI-verified candidate

Run 51735127987 (commit 21531735d7940861a5b3e3e4f3344572ccf93023)
verified the three exact small assets and produced the candidate worker ZIP.
Worker SHA-256: f8625ed1c2c535c1260eeabb49eedc1a581fe9ad93ae20c861c5361622829ca0.
Archive SHA-256: 1ac1fcf6759fceac02d173b3cf72a582df3c90d4cd065db95a1c069e3767308d.
The 600 × 200 English screenshot returned both expected lines in 989 ms;
sampled peak working set was 224,735,232 bytes. This is NOT a Chinese-accuracy
benchmark or a release. Tiny was not tested. The worker lockfile is captured
from this exact run. A rebuilt candidate must be independently verified and
its digest explicitly reviewed before accepting the new pack.

Bilingual guest comparison uses generated Simplified Chinese and mixed text
at normal and compact low-contrast sizes. Both engines see identical pixels.
Reports distinguish exact line match/order, strict/whitespace-normalized CER,
elapsed time and peak memory. WinRT language-pack availability is recorded;
unavailable baseline means no performance or accuracy superiority claim.

## Optional CTC token geometry (candidate 0.1.1)

`paste3000-ocr-paddle.exe small --token-geometry` accepts the same bounded PNG and adds optional source-pixel token quadrilaterals. The default command retains the existing line-only format. Captured CTC alignment is an estimate; a dictionary token may contain multiple graphemes and is not an exact glyph contour. Invalid, mismatched or oversized optional geometry falls back to line boxes without changing recognized text. This candidate is separate from the current app-pinned worker; do not update the host digest until candidate inference and geometry checks pass.

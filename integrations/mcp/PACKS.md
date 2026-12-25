# Paste3000 data packs — v1 contract (draft)

This module is a foundation for authoring **data-only** extensions through
an MCP client. A pack is intentionally **not** a JavaScript/WASM/native
extension, downloaded module, agent tool or permission grant. The validator
runs locally with no dependencies; it imports no filesystem, networking,
process-launch or clipboard API. Use it on JSON-derived data only.

## Manifest

All fields are required. Unknown/missing fields, unsafe identifiers,
non-data properties, unsupported kinds, extra permission declarations and
oversized payloads are rejected. The canonical manifest is at most 64 KiB
in UTF-8. IDs are lowercase ASCII namespace identifiers; versions are stable
numeric SemVer triples. Compatibility is a closed lower and open upper limit.

```json
{
  "format": "paste3000.pack.v1",
  "id": "community.sunrise",
  "name": "Sunrise",
  "version": "1.0.0",
  "compatibility": { "min": "0.4.0", "maxExclusive": "1.0.0" },
  "kind": "theme",
  "permissions": ["theme:preview"],
  "payload": {
    "mode": "dark",
    "tokens": { "background": "#15181e", "accent": "#ffcc33" }
  }
}
```

| Kind | Required capability declaration | Payload |
| --- | --- | --- |
| `theme` | `theme:preview` | `{mode:"light"|"dark"|"both",tokens:{...}}`; only background, surface, text, accent and border, with hex colors. Map onto app-owned CSS variables; no CSS text, selectors, external assets or URLs. |
| `category-rules` | `rules:preview` | `{rules:[{name,match:"literal"|"regex",pattern,group}]}`; max 32 rules, pattern at most 512 UTF-8 bytes, group label at most 128 bytes. Resolve group labels to an existing or explicitly created group in app review, never interpret labels as IDs/paths. |
| `text-transform` | `text:transform` | `{operations:[...]}`; at most 16 steps chosen from trim, normalize-newlines, uppercase, lowercase, collapse-spaces. No script interpolation. |
| `workflow` | `workflow:preview` | `{steps:[{kind:"text-transform",operations:[...]},{kind:"prompt-template",template}]}`; at most 16 steps. Template max 4 KiB, stored as inert text and never dispatched automatically. |

There is no manifest field for a remote URL, executable entry point,
arbitrary files/database paths, model token or access credential. All
capability declarations are preview requirements, **not** permission
grants to a model or client.

## Local MCP integration contract

`packs.mjs` exports:

- `validatePack(input, {appVersion})` accepts manifest JSON or a
  JSON-derived object and returns the normalized manifest. Pass the actual
  app version to check compatibility before review. No install.
- `dryRunPack(input, {text: syntheticSample}, {appVersion})`: fixture
  supplied explicitly by caller; never read the clipboard/history. Input and
  output are at most 16 KiB. Theme fixture must be empty (`{}`).
  Text transforms return output; literal rules return candidate matches;
  regex rules return their indices in `requiresNativeValidation`, not an
  invented match result. Workflow preview runs only deterministic text
  transforms and reports skipped prompts. Every result is a preview
  (`reviewRequired:true, applied:false`).
- `reviewPack(input, {appVersion,installedPack})` validates an install or
  strictly-newer update and returns normalized candidate, operation, and
  previous manifest for rollback. Existing ID and kind must match.
  No registry mutation; `reviewRequired:true, applied:false`.

Regex rules are **not executed by JavaScript**. At app review, compile them
with the existing bounded Rust category-rule engine, test synthetic or
user-selected non-sensitive previews, and resolve target groups. Escape
literal matches as literal regex if converting to that engine. Treat all
names and templates as untrusted text; render escaped, never as HTML or
system instructions.

## Registry/apply contract for a future native integration

1. The agent drafts and validates a pack. Review its canonical manifest and
   required capabilities in the native application's trusted review UI.
   Selection and importing/exporting files remain explicit user actions.
2. App verifies schema independently at the native boundary, checks app
   compatibility, permissions, native regex limits, and current state.
   It displays a bounded before/after preview and asks the user to install,
   update, or decline. No network I/O or automatic model dispatch.
3. Only after explicit approval, the app performs an atomic transaction of
   app-owned records/settings, persists the normalized manifest and a
   previous revision plus affected-state snapshot, and refreshes affected
   UI. Re-check preconditions at commit; stale previews must be regenerated.
4. Roll back using the previous revision and app-owned state snapshot,
   with a fresh native review. Do not delete any user clipboard contents
   or apply unrelated changes. Disabling a pack withdraws its capability.
5. A future marketplace can index public, versioned declarative packs with
   verified immutable hashes and clear source identity, but install/update
   remains user-confirmed. No automatic publishing or importing scripts.

This commit contains only the pure validator and preview/review foundation.
Native registry persistence, GUI import/export, transactional apply/rollback,
actual MCP envelope wiring and market discovery are intentionally not
implemented here. Do not claim them as shipped. Sensitive or unshared clips
remain inaccessible; a pack never expands existing app/agent consent.

Test (Node.js 20+): `node --test integrations/mcp/packs.test.mjs`.
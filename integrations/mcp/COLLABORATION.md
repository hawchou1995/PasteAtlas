# Local agent collaboration — reviewed metadata, text and drafts

This optional, local stdio MCP feature complements the explicit one-item
handoff. It is off by default. Open Preferences → Group management → Agent
collaboration, choose only group names you intend to share, optionally load safe plain-text or saved OCR-text candidates
from one selected group, check individual entries, and confirm the exact
ten-minute grant in the native dialog. Copy the displayed configuration to a
trusted local MCP client. Node.js 20+ is required, without npm dependencies.
The bundled helper has no HTTP server, no network access, no direct database or system
clipboard access, and no tool arguments for paths or shell commands.

While the grant is active, the agent can:

- list_shared_groups: list only the explicitly selected group names and IDs.
  This is a snapshot of metadata, not live clipboard/history or item content.
- list_shared_items and search_shared_items: query the explicitly reviewed,
  immutable shared-text snapshot, not live clipboard history. Limit eight
  individual entries of 512 UTF-8 bytes; search is a bounded literal substring.
  Each result has kind `text` or `imageOcr`. OCR entries must already be recognized
  and saved while OCR is enabled. Only reviewed text is shared, never the image,
  its path, hash, or raw bytes.
- draft_move_items: propose moving one to eight reviewed plain-text items to a selected
  group. Native application rechecks current group and text, source exclusions,
  and privacy status in one transaction. Any stale item rolls back the batch.
  Move attempts consume the grant before the transaction; a fresh grant is required.
  OCR images are not eligible for move proposals.
- draft_create_group, draft_rename_group: propose creating an empty group or
  renaming a shared group.
- draft_category_rule: submit a regex rule draft targeting a shared group.
  The app validates with its bounded Rust regex engine. Preview a synthetic
  sample locally before applying. Rules apply only to future non-sensitive
  captures, not existing history or manually grouped items.
- draft_extension_pack validates a data-only pack against the current app version and queues its canonical manifest for review. preview_extension_pack validates and previews only a caller-supplied synthetic fixture; no model execution or arbitrary code. See PACKS.md.
- draft_theme: propose a CSS theme draft. The app validates it with the same local CSS validator, shows synthetic light/dark previews plus the old/new CSS in an explicit native confirmation, rechecks that the prior theme is unchanged and applies only after consuming an active proposal. The helper cannot apply CSS.
- draft_plugin: inert plugin metadata only; extension packs may be reviewed or dismissed, never installed or executed by the helper.

A successful draft tool call creates one exclusive pending slot; it cannot
overwrite a previously pending draft. In the app, choose Check pending
proposal, inspect the exact data and target, then use the native confirmation
dialog to apply supported operations or dismiss. The UI rechecks the target and
the backend compares the exact proposal and active grant before taking it from
the queue. Rejecting the native dialog makes no change. A failed or invalid
queued proposal can be cleared by revoking and creating a fresh grant.

Revoke access in the app at any time. The helper rechecks the grant file on
every tool call, including in an already-running MCP session. Disabling OCR or
image capture, changing source filters, or replacing/resetting settings revokes
the shared snapshot before the setting takes effect. Grant expiration
is also enforced on both ends. Normal exit/startup removes session grants, and the running app cleans expired
grants. A forced termination may leave the local snapshot until the next startup,
but the helper refuses it after at most ten minutes. The session directory lives
beside, not under, the managed data root; never sync or back it up. If a shared
item becomes private after grant, explicitly revoke immediately.
Previously returned information cannot be recalled from an agent or its model.
Do not use remote MCP routing, sync the private collaboration directory, or
share a client connection with others. Local stdio does not guarantee privacy
after an agent receives results; a cloud model or client may retain them.

## Scope and limitations

This is a safe collaboration foundation, not unrestricted clipboard access:
no unrestricted history search, full clipboard snapshots, file/image reading,
deletion, arbitrary writes, arbitrary CSS execution, or executable plugins are provided.
Only plain text or saved OCR text from a known allowed source, a visible selected group, and
non-sensitive entries can be reviewed. Known password managers, excluded/unknown
sources, secret-shaped text, OTP-like numbers and deceptive control characters
are refused. The current database schema has no locked/vault flag; any future
vault storage must remain outside this interface. Heuristic checks are not a
privacy guarantee, so the owner must inspect every exact selected text. Existing one-item user-reviewed handoff remains separate.
No direct database or history access is provided to a client.

Synthetic tests:

    node --test integrations/mcp/handoff.test.mjs integrations/mcp/collaboration.test.mjs integrations/mcp/packs.test.mjs

The stdio tests use temporary invented metadata and grant files only; they never
open an app profile or real clipboard. Native Rust tests cover scope, expiry
and regex validation. The helper is packaged as the app resource
mcp/pasteatlas-collaboration.mjs alongside mcp/packs.mjs on Windows/macOS; platform packaging and
actual native UI still require CI / desktop verification.

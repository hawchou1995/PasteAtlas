# Local agent collaboration — metadata and reviewed drafts

This optional, local stdio MCP feature complements the explicit one-item
handoff. It is off by default. Open Preferences → Group management → Agent
collaboration, choose only group names you intend to share, and confirm the
ten-minute grant in the native dialog. Copy the displayed configuration to a
trusted local MCP client. Node.js 20+ is required, without npm dependencies.
The bundled helper has no HTTP server, no network access, no database or system
clipboard access, and no tool arguments for paths or shell commands.

While the grant is active, the agent can:

- list_shared_groups: list only the explicitly selected group names and IDs.
  This is a snapshot of metadata, not live clipboard/history or item content.
- draft_create_group, draft_rename_group: propose creating an empty group or
  renaming a shared group.
- draft_category_rule: submit a regex rule draft targeting a shared group.
  The app validates with its bounded Rust regex engine. Preview a synthetic
  sample locally before applying. Rules apply only to future non-sensitive
  captures, not existing history or manually grouped items.
- draft_theme, draft_plugin: submit inert draft text/metadata. The initial
  collaboration release supports review/dismiss only; these are not installed,
  executed or applied by the helper.

A successful draft tool call creates one exclusive pending slot; it cannot
overwrite a previously pending draft. In the app, choose Check pending
proposal, inspect the exact data and target, then use the native confirmation
dialog to apply supported operations or dismiss. The UI rechecks the target and
the backend compares the exact proposal and active grant before taking it from
the queue. Rejecting the native dialog makes no change. A failed or invalid
queued proposal can be cleared by revoking and creating a fresh grant.

Revoke access in the app at any time. The helper rechecks the grant file on
every tool call, including in an already-running MCP session. Grant expiration
is also enforced on both ends. Closing the app does not immediately revoke a
grant: the fixed local metadata snapshot remains accessible until expiration
(maximum ten minutes), so explicitly revoke before closing if necessary.
Previously returned information cannot be recalled from an agent or its model.
Do not use remote MCP routing, sync the private collaboration directory, or
share a client connection with others. Local stdio does not guarantee privacy
after an agent receives results; a cloud model or client may retain them.

## Scope and limitations

This is a safe collaboration foundation, not unrestricted clipboard access:
no bulk history search, clipboard snapshots, file/image reading, item movement,
batch regrouping, deletion, arbitrary writes, theme installation or executable
plugins are provided. Existing one-item user-reviewed handoff remains separate.
Future scoped item sharing must meet independent privacy and native approval
requirements rather than exposing SQLite or exporting entire clipboard history.

Synthetic tests:

    node --test integrations/mcp/handoff.test.mjs integrations/mcp/collaboration.test.mjs

The stdio tests use temporary invented metadata and grant files only; they never
open an app profile or real clipboard. Native Rust tests cover scope, expiry
and regex validation. The helper is packaged as the app resource
mcp/pasteatlas-collaboration.mjs on Windows/macOS; platform packaging and
actual native UI still require CI / desktop verification.

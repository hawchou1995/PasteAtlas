# Shared history query contract (0.6.0-alpha.13)

**Goal:** move one read-only seam into the shared Rust crate without changing stored
data, SQL semantics, Tauri IPC or privacy. Base: alpha.12 rev
`cd90ada0eb540e2568ee25e29bd40a9a6ed5a340`.

**Architecture:** the existing `ClipboardItemQuery` and `ClipboardGroupFilter`
JSON/default contract moves to `paste3000_core::history_query`, re-exported at
the existing Tauri model paths. The existing read-only list projection, prepared
keyword (FTS5 or escaped LIKE), predicates, ordering, pagination, count and
single-list-view by ID move as SQLx query builders, gated by the existing
`sqlite-types` optional feature. The builder does not execute any SQL. The existing
Tauri DB repository owns its pool, executes async SQL and maps into the original
`ClipboardItem` rows; all error context is retained. The Tauri command still
redacts sensitive summaries and computes preview/available actions, app/file
metadata paths and timestamps, and returns the same page DTO.

**Scope guard:** no migration or schema changes, no new pool, no opening real
databases, no import/dedup/write/background work, no privacy policy changes. Full
content lookup/duplicate lookup, update/delete/cleanup/FTS triggers and user data
lifecycle remain in the existing host. The list projection is a raw internal
view, not an authorization boundary. Keep IDs, legacy duplicate rows, counts
and the exact existing pin-first sort/secondary created-at ordering; no new
tie-breaker.

## Task 1: Host baseline contract

- [ ] Add synthetic in-memory fixture tests against current production
  repository (real migration sequence, one test DB per fixture).
- [ ] Include explicit vs tab filter precedence, quoted group ID, pin/favorite,
  sort ties, CJK and LIKE escapes/FTS, list/count pagination, duplicate hashes
  as distinct rows, source app join, image/files/text projection and single row
  refresh. Assert the host redaction step on DB-returned sensitive text while
  the full content remains unchanged.
- [ ] Run hosted Windows tests before implementation. Existing 0.5.2 and
  alpha.12 data recovery gate remains independent.

## Task 2: Shared query seam

- [ ] Add default-feature Serde contract tests (existing camelCase keys/enum
  tags + defaults) and move existing keyword escape tests. Add sqlite-types
  query shape test for bind placeholders and page/count predicate parity.
- [ ] Move original data types and query construction into
  `crates/paste-core/src/history_query.rs`; read-only query API uses the existing
  SQLx optional dependency. Tauri re-exports original types and delegates
  query construction; preserve its asynchronous executors and all host-only
  transformations. Don't duplicate predicate or projection SQL.
- [ ] Run host fixture and existing unit tests unchanged. No production DB or
  real clipboard or native UI tests locally.

## Task 3: Candidate checks

- [ ] Bump candidate version to alpha.13 (package.json, app/core Cargo.toml
  and lockfile package entries; both changelogs). No dependency or toolchain
  version changes.
- [ ] Verify migrations byte-identical, write code unchanged, parameter
  bindings and SQL projection/where/order parity, git diff --check.
- [ ] Hosted Windows CI incl installer smoke, shared core default and explicit
  sqlite-types tests. Candidate only, no main merge/release or user-machine
  install. Report baseline and extraction results separately.

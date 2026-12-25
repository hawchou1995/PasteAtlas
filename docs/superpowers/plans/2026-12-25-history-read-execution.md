# Shared SQLite history read execution (0.6.0-alpha.14)

**Goal:** migrate the actual internal read-only history list, filtered count and
same-projection by-ID execution into the shared crate, preserving current
Tauri behavior and existing storage. Base is alpha.13 exact
`c96c74044cfc2388ac8bc49c88a96dda17f73aa6`.

**Architecture:** existing `sqlite-types` gates a typed, non-Serde internal
`HistoryListRow<Timestamp>` (all 23 database list-projection fields). The
timestamp parameter lets the caller use its already resolved SQLx backend
codec (Tauri's existing `DateTime<Utc>`), without introducing chrono,
runtime or dependency/lock upgrades into core. Shared async functions
`fetch_history_list_page`, `count_history_list`, `find_history_list_item`
accept only the caller-owned `SqlitePool`. They execute the existing
`PreparedHistoryQuery` and same by-ID builder, map into the typed row
and return original SQLx errors. No DB creation, connection, migration,
transaction, runtime bootstrapping, file I/O, writes, full-content reads,
deduplication or authorization. Native GUI may use this same internal
read-only service with its own pool/runtime and timezone codec.

Tauri converts the row by ownership into its existing `ClipboardItem`
DTO; list-query values are moved without copies and host-only paths, previews,
actions and display timestamps retain their former FromRow defaults.
Host wrappers retain existing error contexts and sequential list/count
semantics. Host command authorization, sensitive-text redaction and resource
resolution remain outside the shared raw row. The raw DTO deliberately
does not implement Serialize or Deserialize.

## Steps

- [x] Add synthetic in-memory host baselines: rich and null rows with
  timestamp precision, every projected field, JOIN aliases, raw view vs
  full-content read, UI-only defaults, exact missing-id/count and
  closed-pool list/count/by-ID error context.
- [x] Run hosted baseline against unchanged alpha.13 production code.
- [x] Add optional shared feature compile-contract requiring typed FromRow
  and callable executor API. Confirm RED before source extraction.
- [x] Define shared typed row and execute three reads; no query builder
  or schema changes. Replace only list/count/list-by-ID repository handlers
  and add host owned row conversion.
- [x] Extend host fixture to directly exercise shared execution against the same
  migrated synthetic pool, compare all typed fields via host DTO conversion,
  detect missing rows and SQLx failure; keep all prior host and core tests.
- [ ] Verify SQLx patch versions, codec constraints, default core no normal SQLite
  dependency, unchanged host commands/IPC/writes/migrations/schema, no dependency
  version changes; increment package and Cargo version/lock entries alpha.14.
- [ ] Host and core CI, Windows NSIS and real synthetic 0.5.2 upgrade/
  outage/recovery/closed backup rollback. No local install or real user data,
  no main merge or release. Independent review and final evidence required.

Baseline: `51788067771` Windows cargo-test step SUCCESS,
`a94eb0c972582a7e44680153526c4995b67f14ba`. Actual RED: `51788156724`
shared-core sqlite-types E0432 missing history_read; no-feature contract
passed first; redundant Windows job cancelled. Exact RED test remains unchanged.

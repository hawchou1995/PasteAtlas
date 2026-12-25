# Performance baseline and measurement

## Route bundle regression

Each Tauri WebView now loads only its selected route's modules. The route's
mounted layout reports readiness, after its dynamic import finishes. The
clipboard data, window lifecycle, and other settings APIs are unchanged.

Reproduce on the same machine, Node version and dependency lockfile:

```sh
pnpm exec vite build --manifest
node scripts/check-route-bundles.mjs dist
```

The checker verifies each of the six distinct page modules is a separate lazy
entry (the context menu and submenu share a module), prevents routes from
statically pulling in other page modules, and sums unique JS assets through
the manifest dependency graph.

Synthetic production build comparison, Windows, Node 26.15.1, Vite 7.3.6,
base commit 2233b08, same locked dependencies (bytes, not runtime timings):

| Loaded JavaScript | Base | Candidate | Reduction |
| --- | ---: | ---: | ---: |
| Application entry | 1,746,135 | 733,289 | 58.0% |
| Clipboard incl. dependencies | 1,746,135 | 1,253,702 | 28.2% |
| Clipboard incl. dependencies, gzip | 566,130 | 420,628 | 25.7% |
| Context menu incl. dependencies | 1,746,135 | 766,385 | 56.1% |
| Preview incl. dependencies | 1,746,135 | 1,003,496 | 42.5% |
| Preference incl. dependencies | 1,746,135 | 1,543,553 | 11.6% |

After integrating the 0.2.0 history repair and regex settings UI, the same local production build and gate passed: entry 737,640 bytes (−57.8% vs the base), Clipboard static closure 1,258,053 bytes (−28.0%; gzip −25.4%), ContextMenu 770,736 bytes (−55.9%), and Preview 1,007,847 bytes (−42.3%). These figures include the new features and still do not represent native startup latency. Duplicate captures now retrieve only the existing item ID and skip rule matching and group lookup entirely.

CSS is unchanged in size (about 135.6 kB); total installed JS size is not
the target of code splitting. Additional chunks can trade startup parsing
work for first-load overhead. Measure actual native hotkey latency before
drawing conclusions from these byte counts.

## Window lifecycle timers

Previously each dormant, idle-destroy or destroy-grace deadline allocated a
dedicated sleeping native thread, even when its generation subsequently
became stale. The common scheduler now waits on Tauri's existing async timer
driver: N overlapping deadlines no longer imply N additional OS threads.
After the same deadline the callback still runs on the main thread, using
the existing generation, phase and keepalive checks. Window behavior,
timeouts, preferences, and the separate preview exit-animation timer are
unchanged. Rust CI and native platform lifecycle acceptance are required;
this structural improvement does not establish an overall CPU or RAM ratio.

## Native measurement protocol

Use an isolated test profile containing synthetic text and images only;
do not use personal clipboard history. Compare candidate and baseline on
the same Windows/macOS machine, OS/runtime version, power mode, display
scale, and fixture size (e.g. 100, 1,000, 10,000 entries).

- Startup: process launch to watcher-ready and initial window-ready, 5
  cold and 10 warm trials; report median and p95 independently.
- Runtime: first and repeated open hotkey to visible populated list; search
  input to rendered result. Test copy/paste separately. Aim for p95 below
  200 ms only after measuring a stable baseline.
- Background: after closing the panel, record CPU time delta, host and
  WebView process-tree private bytes, and thread count over at least 5
  minutes; separately measure 30 rapid hide/show cycles. Do not add
  working sets across processes as if shared pages were unique memory.
- Recovery: test rapid hide/show and show during idle destruction,
  before-destroy keepalive protection, first launch and app restart,
  virtualized list scrolling and context menu/preview reopening.

A 100× improvement in a narrowly isolated operation may be possible.
For whole-app launch, CPU time, or memory, report measured numbers and
limits rather than promise a target before profiling.


## 0.5 history hot path (synthetic SQLite)

Reproduce the regression test with `python scripts/test-history-hot-path.py`.
Run the benchmark with `--benchmark 10000` and `--benchmark 30000`.

| Workload | Before median | After median | Ratio |
| --- | ---: | ---: | ---: |
| 10k rows: first page + count | 1.9850 ms | 0.1386 ms | 14.3x |
| 30k rows: first page + count | 7.5111 ms | 0.3266 ms | 23.0x |
| 10k rows: 100 metadata reuses | 3.6064 ms | 0.4489 ms | 8.0x |
| 30k rows: 100 metadata reuses | 3.8824 ms | 0.4691 ms | 8.3x |

In-memory Python SQLite 3.53.4, identical synthetic query projection/order and
fixture, not native application timings. The added index costs 328/1008 KiB at
10k/30k rows and about 7-8 microseconds of insertion overhead per row.
The SQL migration preserves FTS indexing on actual search-text/note and rowid
changes; metadata-only changes no longer rebuild trigrams. Native startup,
background CPU/private memory and UI latency still require separate guest runs.
Root integration repeat at 30k rows: 5.8909 → 0.3095 ms (19.0x);
100 metadata reuses 3.4015 → 0.4450 ms (7.6x). Both runs remove the
temporary sort and retain an index-backed scan. Report the measured range,
not one exact global multiplier.

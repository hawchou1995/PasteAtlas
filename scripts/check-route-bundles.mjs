import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { gzipSync } from "node:zlib";

// Build first: pnpm exec vite build --manifest
// Count each JS asset once, including statically imported dependencies.
const dist = process.argv[2] ?? "dist";
const manifest = JSON.parse(
  readFileSync(join(dist, ".vite", "manifest.json"), "utf8"),
);
const entry = "index.html";
const pages = [
  "Clipboard",
  "ContextMenu",
  "Onboarding",
  "Preference",
  "Preview",
  "Update",
].map((page) => {
  return `src/pages/${page}/index.tsx`;
});

function closure(keys) {
  const seen = new Set();
  function visit(key) {
    if (seen.has(key)) return;
    assert(manifest[key], `Missing manifest entry: ${key}`);
    seen.add(key);
    for (const child of manifest[key].imports ?? []) visit(child);
  }
  for (const key of keys) visit(key);
  return seen;
}

function report(label, keys) {
  const assets = new Set(
    [...keys].map((key) => {
      return manifest[key].file;
    }),
  );
  let bytes = 0;
  let gzipBytes = 0;
  for (const file of assets) {
    const payload = readFileSync(join(dist, file));
    bytes += payload.length;
    gzipBytes += gzipSync(payload).length;
  }
  process.stdout.write(
    `${label}: ${bytes} bytes / ${gzipBytes} gzip bytes (${assets.size} JS files)\n`,
  );
}

assert(manifest[entry]?.isEntry);
const initial = closure([entry]);
report("entry", initial);
for (const page of pages) {
  assert(manifest[page]?.isDynamicEntry, `${page} is no longer lazy`);
  assert(
    manifest[entry].dynamicImports?.includes(page),
    `${page} is not reachable`,
  );
  assert(!initial.has(page), `${page} eagerly loaded by entry`);
  const required = closure([entry, page]);
  for (const other of pages) {
    assert(
      other === page || !required.has(other),
      `${page} eagerly loads ${other}`,
    );
  }
  report(page, required);
}

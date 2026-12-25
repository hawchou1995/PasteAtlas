import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const read = (p) => readFileSync(new URL(`../${p}`, import.meta.url), "utf8");
test("display identity uses Paste3000 while installer and data compatibility remain stable", () => {
  const conf = JSON.parse(read("src-tauri/tauri.conf.json"));
  assert.equal(conf.app.windows[0].title, "Paste3000");
  assert.equal(conf.bundle.shortDescription, "Paste3000");
  assert.equal(conf.productName, "PasteAtlas");
  assert.equal(conf.identifier, "app.pasteatlas.desktop");
  assert.deepEqual(conf.bundle.fileAssociations[0].ext, ["pasteatlasbak"]);
  assert.match(read("index.html"), /<title>Paste3000<\/title>/);
  assert.match(read("src/pages/Clipboard/components/Header.tsx"), /Paste3000/);
  assert.match(
    read("src/pages/Preference/constants.ts"),
    /APP_NAME_PLACEHOLDER = "Paste3000"/,
  );
  assert.doesNotMatch(read("src/pages/Preference/index.tsx"), /\bgetName\(/);
  assert.match(
    read("src-tauri/src/tray/mod.rs"),
    /tooltip\(format!\("Paste3000/,
  );
  assert.match(
    read("src-tauri/src/update.rs"),
    /hawchou1995\/PasteAtlas\/releases/,
  );
  assert.match(read("src-tauri/src/core/paths.rs"), /PasteAtlasData/);
});

test("Muse artwork is retained and desktop/public PNG assets are consistent", () => {
  const png = readFileSync(
    new URL("../src-tauri/assets/logo.png", import.meta.url),
  );
  const webp = readFileSync(
    new URL("../src-tauri/assets/paste3000-muse-source.webp", import.meta.url),
  );
  assert.equal(png.subarray(1, 4).toString(), "PNG");
  assert.equal(png.readUInt32BE(16), 512);
  assert.equal(png.readUInt32BE(20), 512);
  assert.equal(webp.subarray(8, 12).toString(), "WEBP");
  for (const asset of [
    "public/logo.png",
    "public/logo-mac.png",
    "src-tauri/assets/logo-mac.png",
  ]) {
    assert.deepEqual(
      readFileSync(new URL(`../${asset}`, import.meta.url)),
      png,
    );
  }
});

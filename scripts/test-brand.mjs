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
    /hawchou1995\/Paste3000\/releases/,
  );
  assert.match(read("src-tauri/src/core/paths.rs"), /PasteAtlasData/);
});

test("support, repository and release links use the official project", () => {
  const project = "https://github.com/hawchou1995/Paste3000";
  const pkg = JSON.parse(read("package.json"));
  assert.equal(pkg.homepage, `${project}#readme`);
  assert.equal(pkg.repository.url, `git+${project}.git`);
  assert.equal(pkg.bugs.url, `${project}/issues`);
  for (const file of ["src-tauri/Cargo.toml", "src/constants/urls.ts", "src-tauri/src/tray/mod.rs"]) {
    assert.ok(read(file).includes(project), file);
  }
  assert.doesNotMatch(read("src/pages/Update/index.tsx"), /hawchou1995\/PasteAtlas/);
});

test("snapshot choices omit unsupported Netdisk and keep existing providers", () => {
  const modal = read("src/pages/Preference/components/CloudSyncModal.tsx");
  assert.doesNotMatch(modal, /baidu|百度网盘/i);
  for (const kind of ["local", "webDav", "s3", "drive"]) {
    assert.ok(modal.includes(`value: "${kind}"`));
  }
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

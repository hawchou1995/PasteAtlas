import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

const read = (name) =>
  readFileSync(new URL(`../${name}`, import.meta.url), "utf8");
const schema = read("src/pages/Preference/config/preferenceSchema.ts");
const action = read(
  "src/pages/Preference/components/settingControls/ActionControl.tsx",
);

test("MCP collaboration is a first-level, searchable preference action", () => {
  assert.match(schema, /id: "mcp",\s*sections: \[/);
  assert.match(schema, /id: "mcp\.collaboration"/);
  assert.match(action, /MCP_COLLABORATION_SETTING_ID/);
  assert.match(action, /<McpCollaborationModal/);
  assert.match(action, /listClipboardGroups/);
  for (const language of ["zh-CN", "en-US"]) {
    const { schema: locale } = JSON.parse(
      read(`src/locales/${language}/preferences.json`),
    );
    assert.ok(locale.tabs.mcp.title);
    assert.ok(locale.sections.mcp.title);
    assert.ok(locale.settings.mcp.collaboration.title);
    assert.ok(locale.settings.mcp.collaboration.description);
    assert.ok(locale.settings.mcp.collaboration.controlLabel);
    assert.ok(locale.tabs.sync.title);
    assert.ok(locale.settings.sync.configure.title);
  }
});

test("retired HTML history maintenance is absent from preferences and its action handler", () => {
  assert.doesNotMatch(schema, /localData\.(repairHtml|undoHtmlRepair)/);
  assert.doesNotMatch(action, /maintainHtmlHistory|confirmHtmlMaintenance/);
  assert.doesNotMatch(
    read("src-tauri/src/lib.rs"),
    /commands::maintain_html_history/,
  );
  assert.doesNotMatch(read("src/commands/index.ts"), /maintainHtmlHistory/);
  for (const language of ["zh-CN", "en-US"]) {
    const { schema: locale } = JSON.parse(
      read(`src/locales/${language}/preferences.json`),
    );
    assert.equal(locale.settings.localData.repairHtml, undefined);
    assert.equal(locale.settings.localData.undoHtmlRepair, undefined);
  }
});

test("actual preference search resolves MCP and never returns retired maintenance actions", async () => {
  const { createServer } = await import("vite");
  const { fileURLToPath } = await import("node:url");
  const previousWindow = globalThis.window;
  globalThis.window = {
    __TAURI_OS_PLUGIN_INTERNALS__: { platform: "windows" },
  };
  const server = await createServer({
    configFile: false,
    optimizeDeps: { include: [], noDiscovery: true },
    resolve: {
      alias: { "@": fileURLToPath(new URL("../src", import.meta.url)) },
    },
    server: { hmr: false, middlewareMode: true },
  });
  try {
    const { searchPreferenceSettings } = await server.ssrLoadModule(
      "/src/pages/Preference/utils/preferenceSearch.ts",
    );
    for (const language of ["zh-CN", "en-US"]) {
      const { schema: locale } = JSON.parse(
        read(`src/locales/${language}/preferences.json`),
      );
      const translate = (key) =>
        key
          .split(".")
          .slice(1)
          .reduce((object, part) => object?.[part], locale) ?? key;
      const results = searchPreferenceSettings("MCP", translate);
      assert.equal(results[0]?.tab.id, "mcp");
      assert.equal(results[0]?.setting.id, "mcp.collaboration");
      const sync = searchPreferenceSettings("WebDAV", translate);
      assert.equal(sync[0]?.tab.id, "sync");
      assert.equal(sync[0]?.setting.id, "sync.configure");
      assert.equal(
        searchPreferenceSettings("HTML", translate).some(({ setting }) =>
          /repairHtml|undoHtmlRepair/.test(setting.id),
        ),
        false,
      );
    }
  } finally {
    await server.close();
    globalThis.window = previousWindow;
  }
});

test("sync is lazy and keeps unsupported providers unavailable", () => {
  assert.match(schema, /id: "sync.configure"/);
  assert.match(action, /lazy\(\(\) => import\("\.\.\/CloudSyncModal"\)\)/);
  const modal = read("src/pages/Preference/components/CloudSyncModal.tsx");
  for (const kind of ["local", "webDav", "s3", "drive"]) {
    assert.ok(modal.includes(`kind: "${kind}"`));
  }
  assert.match(modal, /disabled: true,[^{}]*value: "baidu"/);
  assert.doesNotMatch(modal, /localStorage|sessionStorage|useEffect/);
  const native = read("src-tauri/src/commands/cloud_sync.rs");
  assert.match(native, /reviewed_sync_items/);
  assert.match(native, /confirm\(&app/);
  assert.match(native, /cloud_sync::seal/);
});

test("busy confirmation dialogs stay open and invalid OCR ports are not submitted", () => {
  for (const name of ["McpCollaborationModal", "CloudSyncModal"]) {
    const modal = read(`src/pages/Preference/components/${name}.tsx`);
    assert.ok(modal.includes("keyboard={!busy}"));
    assert.ok(modal.includes("mask={{ closable: !busy }}"));
  }
  const number = read(
    "src/pages/Preference/components/settingControls/NumberControl.tsx",
  );
  assert.ok(number.includes('setting.id === "capture.ocrPort"'));
  assert.ok(number.includes("Number.isInteger(current)"));
  assert.ok(number.includes("current < 1024"));
  assert.ok(number.includes("setDraft(value)"));
});

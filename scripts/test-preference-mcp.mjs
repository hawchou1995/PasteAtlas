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
  }
});

test("retired HTML history maintenance is absent from preferences and its action handler", () => {
  assert.doesNotMatch(schema, /localData\.(repairHtml|undoHtmlRepair)/);
  assert.doesNotMatch(action, /maintainHtmlHistory|confirmHtmlMaintenance/);
  assert.doesNotMatch(read("src-tauri/src/lib.rs"), /commands::maintain_html_history/);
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

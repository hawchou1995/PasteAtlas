import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { mkdtempSync, rmSync, writeFileSync, symlinkSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { test } from "node:test";

const directory = mkdtempSync(join(tmpdir(), "pasteatlas-mcp-test-"));
const source = fileURLToPath(new URL("./pasteatlas-handoff.mjs", import.meta.url));
const file = join(directory, "handoff.pasteatlas-mcp.json");
const now = () => Date.now();
const make = (overrides = {}) => ({
  format: "pasteatlas.mcp-handoff.v1",
  createdAt: now(),
  text: "synthetic handoff 中文",
  ...overrides,
});
const request = (id, method, params) => ({ jsonrpc: "2.0", id, method, params });
const init = request(1, "initialize", {
  protocolVersion: "2025-11-25",
  capabilities: {},
  clientInfo: { name: "test", version: "1" },
});
const initialized = { jsonrpc: "2.0", method: "notifications/initialized" };
const call = (id, args = {}) => request(id, "tools/call", {
  name: "read_approved_handoff",
  arguments: args,
});
function run(lines, path = file) {
  const result = spawnSync(process.execPath, [source, path], {
    input: lines.map((value) => JSON.stringify(value)).join("\n") + "\n",
    encoding: "utf8",
    timeout: 5000,
  });
  assert.equal(result.status, 0, result.stderr);
  return result.stdout.trim().split("\n").map((line) => JSON.parse(line));
}

test("negotiates, lists only a zero-argument read tool, returns text once", () => {
  writeFileSync(file, JSON.stringify(make()));
  const [handshake, listing, first, second] = run([
    init, initialized, request(2, "tools/list"), call(3), call(4),
  ]);
  assert.equal(handshake.result.protocolVersion, "2025-11-25");
  assert.deepEqual(handshake.result.capabilities, { tools: { listChanged: false } });
  assert.equal(listing.result.tools.length, 1);
  assert.deepEqual(listing.result.tools[0].inputSchema, {
    type: "object", properties: {}, additionalProperties: false,
  });
  assert.equal(first.result.content[0].text, "synthetic handoff 中文");
  assert.equal(first.result.isError, false);
  assert.equal(second.result.isError, true);
});

test("call without initialized handshake, and tool-specified paths, never disclose content", () => {
  writeFileSync(file, JSON.stringify(make()));
  const [unready, handshake, rejected, returned] = run([
    call(0), init, initialized, call(2, { path: "other.pasteatlas-mcp.json" }), call(3),
  ]);
  assert.ok(unready.error);
  assert.ok(handshake.result);
  assert.ok(rejected.error);
  assert.equal(returned.result.content[0].text, "synthetic handoff 中文");
});

test("fails closed on expired/future, invalid structure, oversize and recognized secret", () => {
  const invalid = [
    make({ createdAt: now() - 601000 }),
    make({ createdAt: now() + 10000 }),
    make({ text: "x".repeat(16385) }),
    make({ text: "   " }),
    make({ format: "other" }),
    make({ another: "field" }),
    make({ text: "password = example-secret" }),
    make({ text: "验证码：123456" }),
    make({ text: ["sk-", "a".repeat(40)].join("") }),
  ];
  for (const envelope of invalid) {
    writeFileSync(file, JSON.stringify(envelope));
    const [, response] = run([init, initialized, call(2)]);
    assert.equal(response.result.isError, true);
    assert.doesNotMatch(response.result.content[0].text, /example-secret|123456|aaaaa/);
  }
});

test("rejects non-envelope file and symlink", () => {
  writeFileSync(file, "not json");
  const [, malformed] = run([init, initialized, call(2)]);
  assert.equal(malformed.result.isError, true);
  if (process.platform !== "win32") {
    writeFileSync(file, JSON.stringify(make()));
    const link = join(directory, "linked.pasteatlas-mcp.json");
    symlinkSync(file, link);
    const [, rejected] = run([init, initialized, call(2)], link);
    assert.equal(rejected.result.isError, true);
  }
});

test("MCP tools cannot read files or invoke other functionality", () => {
  writeFileSync(file, JSON.stringify(make()));
  const [, response, unsupported] = run([
    init, initialized,
    request(2, "tools/call", { name: "list_clipboard", arguments: {} }),
    request(3, "resources/read", { uri: "file:///other" }),
  ]);
  assert.ok(response.error);
  assert.ok(unsupported.error);
});

process.on("exit", () => rmSync(directory, { recursive: true, force: true }));

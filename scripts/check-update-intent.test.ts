import assert from "node:assert/strict";
import { test } from "node:test";
import { resolveUpdateStatus } from "../src/pages/Update/updateCheck";

const candidate = (version: string, downloaded = false) => ({
  body: null,
  currentVersion: "0.3.1",
  date: null,
  downloaded,
  downloadUrl: `https://example.invalid/${version}`,
  target: "windows-x86_64",
  version,
});
const cached = {
  configured: true,
  currentVersion: "0.3.1",
  manualCheckRequested: true,
  update: candidate("0.3.2"),
};
const fresh = {
  ...cached,
  manualCheckRequested: false,
  update: candidate("0.3.3"),
};

test("explicit About check fetches the newer version even if an older update is cached", async () => {
  let requests = 0;
  const status = await resolveUpdateStatus(cached, true, async () => {
    requests++;
    return fresh;
  });
  assert.equal(status.update?.version, "0.3.3");
  assert.equal(requests, 1);
});
test("auto-open uses its cached candidate without another request", async () => {
  const automatic = { ...cached, manualCheckRequested: false };
  assert.equal(
    await resolveUpdateStatus(automatic, true, async () => {
      throw new Error("unexpected network call");
    }),
    automatic,
  );
});
test("unsigned builds never request an update, including a manual refresh", async () => {
  const unsigned = { ...cached, configured: false, update: null };
  assert.equal(
    await resolveUpdateStatus(unsigned, false, async () => {
      throw new Error("unexpected network call");
    }),
    unsigned,
  );
});
test("refresh returns the backend-verified downloaded state", async () => {
  const ready = { ...fresh, update: candidate("0.3.2", true) };
  assert.equal(
    (await resolveUpdateStatus(cached, false, async () => ready)).update
      ?.downloaded,
    true,
  );
});

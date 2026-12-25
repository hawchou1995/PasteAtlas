import assert from "node:assert/strict";
import test from "node:test";
import { commitReviewedTheme } from "../src/pages/Preference/services/reviewedTheme";

test("reviewed theme validates, consumes grant, and saves only the exact approved draft", async () => {
  const calls: string[] = [];
  const result = await commitReviewedTheme(
    { before: "", css: ":root {}" },
    ":root {}",
    () => "",
    async () => {
      calls.push("validate");
    },
    async () => {
      calls.push("consume");
    },
    async (css) => {
      calls.push(css);
    },
  );
  assert.equal(result, true);
  assert.deepEqual(calls, ["validate", "consume", ":root {}"]);
});

test("changed, invalid or revoked theme proposals never save", async () => {
  let saves = 0;
  let current = "old";
  const approve = { before: "old", css: "new" };
  const save = async () => {
    saves++;
  };
  assert.equal(
    await commitReviewedTheme(
      approve,
      "different",
      () => current,
      async () => {},
      async () => {},
      save,
    ),
    false,
  );
  await assert.rejects(
    commitReviewedTheme(
      approve,
      "new",
      () => current,
      async () => {
        throw Error("invalid");
      },
      async () => {},
      save,
    ),
  );
  await assert.rejects(
    commitReviewedTheme(
      approve,
      "new",
      () => current,
      async () => {},
      async () => {
        throw Error("revoked");
      },
      save,
    ),
  );
  assert.equal(
    await commitReviewedTheme(
      approve,
      "new",
      () => current,
      async () => {
        current = "changed";
      },
      async () => {},
      save,
    ),
    false,
  );
  assert.equal(saves, 0);
});

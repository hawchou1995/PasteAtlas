import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import test from "node:test";

test("MCP themes use the normal local validation and explicit review, not direct agent writes", () => {
  const source = readFileSync(
    new URL(
      "../src/pages/Preference/components/McpCollaborationModal.tsx",
      import.meta.url,
    ),
    "utf8",
  );
  assert.match(source, /validateThemeCss\(/);
  assert.match(source, /themeReview\?\.css === action\.css/);
  assert.match(source, /await confirm\(/);
  assert.match(source, /await commitReviewedTheme\(/);
});

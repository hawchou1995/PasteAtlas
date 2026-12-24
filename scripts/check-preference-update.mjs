import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import ts from "typescript";

const schema = ts.createSourceFile(
  "preferenceSchema.ts",
  readFileSync(
    new URL(
      "../src/pages/Preference/config/preferenceSchema.ts",
      import.meta.url,
    ),
    "utf8",
  ),
  ts.ScriptTarget.Latest,
  true,
);
const prop = (object, name) =>
  object.properties.find((entry) => entry.name?.getText(schema) === name)
    ?.initializer;
const declaration = schema.statements
  .filter(ts.isVariableStatement)
  .flatMap((statement) => [...statement.declarationList.declarations])
  .find((entry) => entry.name.getText(schema) === "preferenceTabs");
const about = declaration.initializer.elements.find(
  (tab) => prop(tab, "id").text === "about",
);

test("About exposes one update card with check, scheduling and GitHub in order", () => {
  const sections = prop(about, "sections").elements;
  assert.equal(sections.length, 1);
  assert.deepEqual(
    prop(sections[0], "settings").elements.map((row) => prop(row, "id").text),
    [
      "about.checkUpdates",
      "updates.autoCheck",
      "updates.frequency",
      "about.github",
    ],
  );
});

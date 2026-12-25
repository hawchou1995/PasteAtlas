import assert from "node:assert/strict";
import test from "node:test";
import {
  ocrMarkdown,
  ocrTsv,
} from "../src/pages/Clipboard/components/cards/ocrExport.ts";

test("rectangular layout becomes markdown table", () => {
  assert.equal(
    ocrMarkdown("Name\tQty\nBox\t2"),
    "| Name | Qty |\n| --- | --- |\n| Box | 2 |",
  );
});
test("irregular or simple text remains text", () => {
  assert.equal(ocrMarkdown("Name\tQty\nNote"), "Name\tQty\nNote");
});
test("escape markdown pipes and spreadsheet formulas", () => {
  assert.equal(
    ocrMarkdown("A|B\tC\nx\ty"),
    "| A\\|B | C |\n| --- | --- |\n| x | y |",
  );
  assert.equal(ocrTsv("Name\tQty\n=1+1\t2"), "Name\tQty\n'=1+1\t2");
});

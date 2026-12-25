import assert from "node:assert/strict";
import { themeSurfaceStyle } from "../src/styles/customTheme";
import { industrialPalettes } from "../src/styles/industrialTheme";

const Y = (hex: string) => {
  const n =
    hex
      .slice(1)
      .match(/../g)
      ?.map((x) => Number.parseInt(x, 16) / 255) ?? [];
  const v = n.map((x) =>
    x <= 0.04045 ? x / 12.92 : ((x + 0.055) / 1.055) ** 2.4,
  );
  return 0.2126 * v[0] + 0.7152 * v[1] + 0.0722 * v[2];
};
const contrast = (a: string, b: string) =>
  (Math.max(Y(a), Y(b)) + 0.05) / (Math.min(Y(a), Y(b)) + 0.05);
for (const [name, p] of Object.entries(industrialPalettes)) {
  for (const [fg, bg] of [
    [p.text, p.base],
    [p.text, p.surface],
    [p.muted, p.surface],
    [p.muted, p.base],
    [p.text, p.selected],
    [p.onPrimary, p.primary],
  ]) {
    const c = contrast(fg, bg);
    process.stdout.write(`${name} ${fg} ${bg} ${c.toFixed(2)}\n`);
    assert(c >= 4.5, `WCAG AA contrast: ${name} ${fg} ${bg}`);
  }
}
process.stdout.write("PasteAtlas theme contrast OK\n");

// CSS drafts are rendered as per-surface inline token values, never a global stylesheet.
const fixture = {
  dark: { "--atlas-base": "#def" },
  light: { "--atlas-base": "#abc", "--atlas-card-radius": "8px" },
};
assert.deepEqual(themeSurfaceStyle("light", null), {});
assert.deepEqual(themeSurfaceStyle("light", fixture), fixture.light);
assert.deepEqual(themeSurfaceStyle("dark", fixture), fixture.dark);
assert.deepEqual(
  themeSurfaceStyle("dark", null, true),
  Object.fromEntries(
    Object.entries(industrialPalettes.dark).map(([key, value]) => [
      `--atlas-${key}`,
      value,
    ]),
  ),
);
assert.equal(
  (themeSurfaceStyle("dark", fixture, true) as Record<string, unknown>)[
    "--atlas-base"
  ],
  "#def",
);
process.stdout.write("Custom theme surface and mode isolation OK\n");

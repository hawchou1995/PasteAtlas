import type { CSSProperties } from "react";
import type { ValidatedThemeCss } from "@/commands";
import { industrialPalettes } from "./industrialTheme";

export const MAX_THEME_CSS_BYTES = 16 * 1024;
export type ThemeMode = "light" | "dark";

export const exampleThemeCss = `:root {
  --atlas-card-radius: 8px;
  --atlas-card-padding: 12px;
  --atlas-card-gap: 6px;
  --atlas-card-font-size: 14px;
  --atlas-wordmark-weight: 700;
}
.light {
  --atlas-base: #f0f4f5;
  --atlas-surface: #ffffff;
  --atlas-primary: #276563;
  --atlas-selected: #d4efeb;
}
.dark {
  --atlas-base: #102024;
  --atlas-surface: #213338;
  --atlas-primary: #6ac8b8;
  --atlas-selected: #294a45;
}`;

/** Only tokens returned by the local Rust validator may be passed here. */
export function themeSurfaceStyle(
  mode: ThemeMode,
  tokens: ValidatedThemeCss | null,
  includeBase = false,
): CSSProperties {
  const base = includeBase
    ? Object.fromEntries(
        Object.entries(industrialPalettes[mode]).map(([key, value]) => {
          return [`--atlas-${key}`, value];
        }),
      )
    : {};
  return { ...base, ...tokens?.[mode] } as CSSProperties;
}

import type { ThemeConfig } from "antd";

/** Original industrial editorial tokens: warm paper by day, graphite by night. */
export const industrialPalettes = {
  light: {
    base: "#F0EFEA",
    surface: "#FAF9F4",
    text: "#202522",
    muted: "#565E58",
    border: "#C7C9BF",
    line: "#DADBD2",
    primary: "#735800",
    signal: "#E8C746",
    selected: "#FFF3C1",
    onPrimary: "#FFFFFF",
    error: "#B32631",
    success: "#286647",
  },
  dark: {
    base: "#111619",
    surface: "#1B2226",
    text: "#F2F1E9",
    muted: "#ACB6B5",
    border: "#505B60",
    line: "#374145",
    primary: "#F1CD52",
    signal: "#F1CD52",
    selected: "#333023",
    onPrimary: "#181B19",
    error: "#F18F8F",
    success: "#82BD9D",
  },
} as const;

export const industrialToken = (
  mode: "light" | "dark",
): ThemeConfig["token"] => {
  const p = industrialPalettes[mode];
  return {
    colorPrimary: p.primary,
    colorInfo: p.primary,
    colorSuccess: p.success,
    colorError: p.error,
    colorBgBase: p.base,
    colorBgLayout: p.base,
    colorBgContainer: p.surface,
    colorBgElevated: p.surface,
    colorText: p.text,
    colorTextBase: p.text,
    colorTextSecondary: p.muted,
    colorTextTertiary: p.muted,
    colorTextPlaceholder: p.muted,
    colorBorder: p.border,
    colorBorderSecondary: p.line,
    colorPrimaryBg: p.selected,
    colorTextLightSolid: p.onPrimary,
    borderRadius: 2,
    borderRadiusSM: 2,
    borderRadiusLG: 4,
    fontFamily: '"Segoe UI", "PingFang SC", "Microsoft YaHei", sans-serif',
    fontSize: 13,
    controlHeight: 30,
  };
};

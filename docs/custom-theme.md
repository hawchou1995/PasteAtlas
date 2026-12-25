# Local custom CSS themes

Settings → Interface → Appearance → **Custom Theme (CSS)** allows the user to edit, import, preview, export and explicitly apply a local theme, or reset the draft to the built-in palette. The preview contains synthetic text only. Applying an empty draft restores defaults.

A theme is a **restricted CSS declaration file**, not an arbitrary stylesheet. The Rust validator parses the file into light and dark token maps and the webview passes those maps to the clipboard surface only. No stylesheet, HTML or script is injected. `:root` supplies shared defaults; mode-specific blocks override them regardless of source order. Duplicate declarations in the same scope use the last value. Comments and a final optional semicolon are supported. Files are limited to 16 KiB UTF-8.

```css
:root {
  --atlas-card-radius: 8px;
  --atlas-card-padding: 12px;
  --atlas-card-gap: 6px;
  --atlas-card-font-size: 14px;
}
.light {
  --atlas-base: #f0f4f5;
  --atlas-surface: #fff;
  --atlas-primary: #276563;
}
.dark {
  --atlas-base: #102024;
  --atlas-surface: #213338;
  --atlas-primary: #6ac8b8;
}
```

| Token | Accepted value |
| --- | --- |
| `--atlas-base`, `--atlas-surface`, `--atlas-text`, `--atlas-muted`, `--atlas-border`, `--atlas-line`, `--atlas-primary`, `--atlas-signal`, `--atlas-selected` | Opaque hex colors (#RGB or #RRGGBB) |
| `--atlas-card-radius` | 0–18px |
| `--atlas-card-padding` | 4–20px |
| `--atlas-card-gap` | 2–16px |
| `--atlas-card-border-width` | 1–3px |
| `--atlas-card-font-size` | 11–18px |
| `--atlas-wordmark-size` | 13–22px |
| `--atlas-status-size` | 10–15px |
| `--atlas-wordmark-weight` | 400 / 500 / 600 / 700 / 800 |

The built-in focus indicator, permissions, settings, security-sensitive dialogs and confirmation controls are not exposed as customizable selectors. No selectors other than the three scopes above, no URLs, @import, media or other at-rules, escapes in values, functions, custom property references, opacity, position, visibility, display, or arbitrary properties are allowed. These deliberate limits protect interaction affordances and eliminate resource fetching.

## Local integration contract

- Rust: `crate::settings::validate_theme_css(&str) -> Result<ValidatedThemeCss>`.
- Tauri command `validate_theme_css({css})`: returns `{light: Record<string,string>, dark: Record<string,string>}`, never modifies preferences. Rejected drafts have an error; the UI preserves the draft but does not apply it.
- Persisted setting: `appearance.customThemeCss` (string; absent fields default to empty). `update_settings` validates before saving. Invalid theme CSS from an edited settings file is discarded at startup without resetting other preferences.
- An external integration may prepare a draft and call the same pure validator. It should not call generic settings writes itself: offer a visible draft for the user to review, preview and apply. This feature itself does not add an MCP endpoint.
- Native import/export dialogs open only after a user action. No caller-supplied paths are accepted; import reads at most 16 KiB of explicit CSS input and export revalidates the draft. Native Windows/macOS dialog behavior must still be verified in real installs.

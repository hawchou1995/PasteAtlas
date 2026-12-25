use std::collections::BTreeMap;

use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThemeCssError(&'static str);
impl std::fmt::Display for ThemeCssError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self.0) }
}
impl std::error::Error for ThemeCssError {}
type Result<T> = std::result::Result<T, ThemeCssError>;

/// A local theme is a deliberately restricted CSS declaration file, never an
/// injected stylesheet. The frontend receives only these validated tokens.
pub const MAX_THEME_CSS_BYTES: usize = 16 * 1024;

type Tokens = BTreeMap<String, String>;

#[derive(Debug, Default, Serialize, PartialEq, Eq)]
pub struct ValidatedThemeCss {
    pub light: Tokens,
    pub dark: Tokens,
}

pub fn validate_theme_css(css: &str) -> Result<ValidatedThemeCss> {
    if css.len() > MAX_THEME_CSS_BYTES {
        return invalid("theme CSS exceeds 16 KiB");
    }
    let clean = strip_comments(css)?;
    let (mut shared, mut light, mut dark) = (Tokens::new(), Tokens::new(), Tokens::new());
    let mut rest = clean.trim();
    while !rest.is_empty() {
        let (selector, rules) = rest
            .split_once('{')
            .ok_or_else(|| error("expected theme block"))?;
        let (declarations, next) = rules
            .split_once('}')
            .ok_or_else(|| error("unterminated theme block"))?;
        let target = match selector.trim() {
            ":root" => &mut shared,
            ".light" => &mut light,
            ".dark" => &mut dark,
            _ => return invalid("unsupported theme selector"),
        };
        for declaration in declarations
            .split(';')
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let (key, value) = declaration
                .split_once(':')
                .ok_or_else(|| error("invalid theme declaration"))?;
            let (key, value) = (key.trim(), value.trim());
            if !valid_token(key, value) {
                return invalid("unsupported theme token or value");
            }
            target.insert(key.to_owned(), value.to_owned());
        }
        rest = next.trim();
    }
    let mut resolved_light = shared.clone();
    resolved_light.extend(light);
    shared.extend(dark);
    Ok(ValidatedThemeCss {
        light: resolved_light,
        dark: shared,
    })
}

fn strip_comments(css: &str) -> Result<String> {
    let mut result = String::with_capacity(css.len());
    let mut rest = css;
    while let Some((before, comment)) = rest.split_once("/*") {
        let (_, next) = comment
            .split_once("*/")
            .ok_or_else(|| error("unterminated theme comment"))?;
        result.push_str(before);
        result.push(' ');
        rest = next;
    }
    result.push_str(rest);
    Ok(result)
}

fn error(message: &'static str) -> ThemeCssError { ThemeCssError(message) }

fn invalid<T>(message: &'static str) -> Result<T> {
    Err(error(message))
}

fn bounded_px(value: &str, min: u8, max: u8) -> bool {
    let Some(number) = value.strip_suffix("px") else {
        return false;
    };
    !number.is_empty()
        && number.bytes().all(|byte| byte.is_ascii_digit())
        && number
            .parse::<u8>()
            .is_ok_and(|number| (min..=max).contains(&number))
}

fn valid_token(key: &str, value: &str) -> bool {
    match key {
        "--atlas-base" | "--atlas-surface" | "--atlas-text" | "--atlas-muted" | "--atlas-border"
        | "--atlas-line" | "--atlas-primary" | "--atlas-signal" | "--atlas-selected" => {
            value.strip_prefix('#').is_some_and(|hex| {
                matches!(hex.len(), 3 | 6) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
            })
        }
        "--atlas-card-radius" => bounded_px(value, 0, 18),
        "--atlas-card-padding" => bounded_px(value, 4, 20),
        "--atlas-card-gap" => bounded_px(value, 2, 16),
        "--atlas-card-border-width" => bounded_px(value, 1, 3),
        "--atlas-card-font-size" => bounded_px(value, 11, 18),
        "--atlas-wordmark-size" => bounded_px(value, 13, 22),
        "--atlas-status-size" => bounded_px(value, 10, 15),
        "--atlas-wordmark-weight" => matches!(value, "400" | "500" | "600" | "700" | "800"),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merges_shared_and_mode_tokens_without_injecting_css() {
        let result = validate_theme_css(
            r#"
            /* a theme */ :root { --atlas-base: #123abc; --atlas-card-padding: 8px; }
            .dark { --atlas-base: #abc; --atlas-wordmark-weight: 800 }
            .light { --atlas-card-radius: 12px }
        "#,
        )
        .unwrap();
        assert_eq!(result.light["--atlas-base"], "#123abc");
        assert_eq!(result.light["--atlas-card-radius"], "12px");
        assert_eq!(result.dark["--atlas-base"], "#abc");
        assert_eq!(result.dark["--atlas-card-padding"], "8px");
        assert_eq!(result.dark["--atlas-wordmark-weight"], "800");
        assert!(!result.dark.contains_key("--atlas-card-radius"));
        assert_eq!(
            validate_theme_css("  /* reset */ ").unwrap(),
            ValidatedThemeCss::default()
        );
    }

    #[test]
    fn rejects_untrusted_syntax_and_other_surfaces() {
        for css in [
            "@import 'https://example.test/a.css';",
            ":root { --atlas-base: url(https://example.test/) }",
            ":root { --atlas-base: var(--secret) }",
            ":root { --atlas-base: '#123' }",
            ":root { --atlas-base: #123 !important }",
            ":root { --atlas-base: #123; position:fixed }",
            ":root { --atlas-base: #123; opacity:0 }",
            ":root { --atlas-base: #1234 }",
            ".ant-modal { --atlas-base: #fff }",
            ".dark, .light { --atlas-base: #123 }",
            ":root { --atlas-base: #123",
            ":root { --atlas-card-padding: 400px }",
            ":root { --atlas-card-border-width: 0px }",
            ":root { --atlas-wordmark-weight: 999 }",
            ":root { --atlas-base: #123; --atlas-onPrimary: #fff }",
            ":root { --atlas-base: #123 } /* unfinished",
            ":root { --atlas-base: #1\\32 3 }",
        ] {
            assert!(validate_theme_css(css).is_err(), "{css}");
        }
        assert!(validate_theme_css(&" ".repeat(MAX_THEME_CSS_BYTES + 1)).is_err());
    }
}

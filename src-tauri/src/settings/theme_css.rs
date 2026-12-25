//! Host error adapter; all theme-token parsing and validation live in the shared core.
pub use paste3000_core::theme_css::{ValidatedThemeCss, MAX_THEME_CSS_BYTES};
use crate::core::{AppError, Result};
pub fn validate_theme_css(css: &str) -> Result<ValidatedThemeCss> {
    paste3000_core::theme_css::validate_theme_css(css).map_err(|e| AppError::Other(anyhow::Error::new(e)))
}

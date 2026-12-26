//! Shared clipboard classification and privacy rules. No Tauri or OS UI dependencies.

use serde::{Deserialize, Serialize};

pub mod category_rules;
pub mod detect;
#[cfg(feature = "sqlite-types")]
pub mod group_read;
#[cfg(feature = "sqlite-types")]
pub mod history_metadata;
pub mod history_query;
#[cfg(feature = "sqlite-types")]
pub mod history_read;
pub mod history_view;
#[cfg(feature = "sqlite-types")]
pub mod history_write;
pub mod image_text;
pub mod ocr_layout;
pub mod paths;
pub mod secrets;
pub mod settings;
pub mod settings_file;
#[cfg(feature = "encrypted-sync")]
pub mod sync_cipher;
pub mod sync_journal;
pub mod theme_css;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "sqlite-types", derive(sqlx::Type))]
#[cfg_attr(feature = "sqlite-types", sqlx(rename_all = "lowercase"))]
#[serde(rename_all = "lowercase")]
pub enum ClipboardKind {
    Text,
    Image,
    Files,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "sqlite-types", derive(sqlx::Type))]
#[cfg_attr(feature = "sqlite-types", sqlx(rename_all = "lowercase"))]
#[serde(rename_all = "lowercase")]
pub enum ClipboardSubKind {
    Rtf,
    Html,
    Url,
    Email,
    Color,
    Path,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "sqlite-types", derive(sqlx::Type))]
#[cfg_attr(feature = "sqlite-types", sqlx(rename_all = "lowercase"))]
#[serde(rename_all = "lowercase")]
pub enum Platform {
    Macos,
    Windows,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum ClipboardItemSort {
    #[serde(rename = "createdAtDesc")]
    CreatedAt,
    #[default]
    #[serde(rename = "updatedAtDesc")]
    UpdatedAt,
    #[serde(rename = "useCountDesc")]
    UseCount,
}

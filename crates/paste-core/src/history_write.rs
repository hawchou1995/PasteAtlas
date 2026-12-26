//! Shared SQLite capture upsert on a caller-owned pool.
//!
//! The caller owns schema migrations, pool configuration (foreign keys, busy
//! timeout), authorization and post-commit notifications. SQLx errors are
//! returned unchanged; failed transactions roll back on drop.

use chrono::{DateTime, Utc};
use sqlx::{Executor, Sqlite, SqlitePool};

use crate::{ClipboardKind, ClipboardSubKind, Platform};

/// Borrowed 21-column payload for `clipboard_items` capture writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureItem<'a> {
    pub id: &'a str,
    pub kind: ClipboardKind,
    pub sub_kind: Option<ClipboardSubKind>,
    pub group_id: Option<&'a str>,
    pub source_app_id: Option<&'a str>,
    pub content: &'a str,
    pub content_hash: &'a str,
    pub search_text: Option<&'a str>,
    pub summary: Option<&'a str>,
    pub file_types: Option<&'a str>,
    pub size: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub use_count: i64,
    pub is_favorite: bool,
    pub is_pinned: bool,
    pub is_sensitive: bool,
    pub platform: Platform,
    pub note: Option<&'a str>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertResult {
    pub id: String,
    pub deduplicated: bool,
}

/// `blake3("<kind>:<content>")`; the kind tag keeps identical text and file payloads distinct.
pub fn content_hash(kind: ClipboardKind, content: &str) -> String {
    let mut hasher = blake3::Hasher::new();
    hasher.update(kind_tag(kind).as_bytes());
    hasher.update(b":");
    hasher.update(content.as_bytes());
    hasher.finalize().to_hex().to_string()
}

fn kind_tag(kind: ClipboardKind) -> &'static str {
    match kind {
        ClipboardKind::Text => "text",
        ClipboardKind::Image => "image",
        ClipboardKind::Files => "files",
    }
}

pub async fn upsert_item(
    pool: &SqlitePool,
    item: &CaptureItem<'_>,
) -> Result<UpsertResult, sqlx::Error> {
    upsert_item_with_groups(pool, item, std::iter::empty()).await
}

/// Deduplicate before consuming group candidates. Historical duplicates stay in place:
/// only the newest `created_at` row is bumped. Under `BEGIN IMMEDIATE` the hash is
/// rechecked so a concurrent writer between the fast-path probe and lock acquisition
/// cannot produce a second row. Group candidates apply only to unsensitive ungrouped
/// text with no explicit group; a failed grouped insert retries ungrouped in the same
/// transaction, and only a committed insert returns `deduplicated: false`.
pub async fn upsert_item_with_groups<'a>(
    pool: &SqlitePool,
    item: &CaptureItem<'_>,
    candidates: impl Iterator<Item = &'a str> + Send,
) -> Result<UpsertResult, sqlx::Error> {
    if let Some(id) = bump_duplicate(pool, item.content_hash).await? {
        return Ok(UpsertResult {
            id,
            deduplicated: true,
        });
    }

    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(id) = bump_duplicate(&mut *tx, item.content_hash).await? {
        tx.commit().await?;
        return Ok(UpsertResult {
            id,
            deduplicated: true,
        });
    }

    if item.kind == ClipboardKind::Text && item.group_id.is_none() && !item.is_sensitive {
        for id in candidates {
            match sqlx::query_scalar::<_, String>("SELECT id FROM clipboard_groups WHERE id = ?")
                .bind(id)
                .fetch_optional(&mut *tx)
                .await
            {
                Ok(Some(group)) => {
                    let grouped = CaptureItem {
                        group_id: Some(group.as_str()),
                        ..*item
                    };
                    if insert_item(&mut *tx, &grouped).await.is_ok() {
                        tx.commit().await?;
                        return Ok(UpsertResult {
                            id: item.id.to_owned(),
                            deduplicated: false,
                        });
                    }
                    log::warn!("automatic category insert failed; retrying ungrouped");
                    break;
                }
                Ok(None) => {}
                Err(_) => {
                    log::warn!("automatic category lookup failed; saving ungrouped");
                    break;
                }
            }
        }
    }

    insert_item(&mut *tx, item).await?;
    tx.commit().await?;
    Ok(UpsertResult {
        id: item.id.to_owned(),
        deduplicated: false,
    })
}

async fn bump_duplicate<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    hash: &'e str,
) -> Result<Option<String>, sqlx::Error> {
    sqlx::query_scalar(
        "UPDATE clipboard_items SET use_count = use_count + 1, updated_at = ?
         WHERE id = (SELECT id FROM clipboard_items WHERE content_hash = ? ORDER BY created_at DESC LIMIT 1)
         RETURNING id",
    )
    .bind(Utc::now())
    .bind(hash)
    .fetch_optional(executor)
    .await
}

/// Insert without deduplication on the supplied connection or transaction.
pub async fn insert_item<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    item: &CaptureItem<'_>,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO clipboard_items \
         (id, kind, sub_kind, group_id, source_app_id, content, content_hash, search_text, \
          summary, file_types, size, width, height, use_count, is_favorite, is_pinned, is_sensitive, platform, note, \
          created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(item.id)
    .bind(item.kind)
    .bind(item.sub_kind)
    .bind(item.group_id)
    .bind(item.source_app_id)
    .bind(item.content)
    .bind(item.content_hash)
    .bind(item.search_text)
    .bind(item.summary)
    .bind(item.file_types)
    .bind(item.size)
    .bind(item.width)
    .bind(item.height)
    .bind(item.use_count)
    .bind(item.is_favorite)
    .bind(item.is_pinned)
    .bind(item.is_sensitive)
    .bind(item.platform)
    .bind(item.note)
    .bind(item.created_at)
    .bind(item.updated_at)
    .execute(executor)
    .await?;
    Ok(())
}

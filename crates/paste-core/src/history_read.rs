//! Internal read-only execution of the shared history list projection.
//! The caller owns its pool/runtime and is responsible for authorization,
//! redaction, UI enrichment and full-content operations.

use crate::history_query::{list_item_by_id_query, PreparedHistoryQuery};
use crate::{ClipboardKind, ClipboardSubKind, Platform};
use sqlx::{sqlite::SqliteRow, FromRow, SqlitePool};

/// Typed raw history list-view row. All fields are owned. Timestamp is decoded
/// by the caller's existing SQLx codec (e.g. the Tauri host DateTime<Utc>),
/// so this core does not change timestamp parsing or add a runtime dependency.
///
/// This internal row is not an authorized or redacted UI/MCP response. Do not
/// implement Serde on the raw row: the host must enforce its privacy boundary
/// and build its own public representation.
///
/// ```compile_fail
/// use paste3000_core::history_read::HistoryListRow;
/// fn direct_export(row: &HistoryListRow<String>) {
///     let _ = serde_json::to_value(row);
/// }
/// ```
#[derive(FromRow)]
pub struct HistoryListRow<Timestamp> {
    pub id: String,
    pub kind: ClipboardKind,
    pub sub_kind: Option<ClipboardSubKind>,
    pub group_id: Option<String>,
    pub source_app_id: Option<String>,
    pub content: String,
    pub content_hash: String,
    pub search_text: Option<String>,
    pub summary: Option<String>,
    pub file_types: Option<String>,
    pub size: Option<i64>,
    pub width: Option<i64>,
    pub height: Option<i64>,
    pub use_count: i64,
    pub is_favorite: bool,
    pub is_pinned: bool,
    pub is_sensitive: bool,
    pub platform: Platform,
    pub note: Option<String>,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
    #[sqlx(default)]
    pub source_app_name: Option<String>,
    #[sqlx(default)]
    pub source_app_icon_file: Option<String>,
}

/// Execute the existing filtered list projection on a caller-owned pool.
/// This does not open a database, change rows or apply UI redaction.
pub async fn fetch_history_list_page<Timestamp>(
    pool: &SqlitePool,
    prepared: &PreparedHistoryQuery<'_>,
) -> Result<Vec<HistoryListRow<Timestamp>>, sqlx::Error>
where
    HistoryListRow<Timestamp>: for<'r> FromRow<'r, SqliteRow> + Send + Unpin,
{
    let mut qb = prepared.page();
    qb.build_query_as::<HistoryListRow<Timestamp>>()
        .fetch_all(pool)
        .await
}

/// Count exactly the same prepared filters, independently of paging/order.
/// As before, list and count are separate reads, not a snapshot transaction.
pub async fn count_history_list(
    pool: &SqlitePool,
    prepared: &PreparedHistoryQuery<'_>,
) -> Result<i64, sqlx::Error> {
    let mut qb = prepared.count();
    let row: (i64,) = qb.build_query_as().fetch_one(pool).await?;
    Ok(row.0)
}

/// Fetch one row using the same raw list-view projection, not full content.
/// Missing IDs return None; SQLx errors propagate unchanged.
pub async fn find_history_list_item<Timestamp>(
    pool: &SqlitePool,
    id: &str,
) -> Result<Option<HistoryListRow<Timestamp>>, sqlx::Error>
where
    HistoryListRow<Timestamp>: for<'r> FromRow<'r, SqliteRow> + Send + Unpin,
{
    let mut qb = list_item_by_id_query(id);
    qb.build_query_as::<HistoryListRow<Timestamp>>()
        .fetch_optional(pool)
        .await
}

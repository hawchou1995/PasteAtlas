//! Internal, read-only SQLite group queries on the caller's pool.
//! The host retains its own response model, timestamp codec, error context and
//! next-sort-order arithmetic.

use sqlx::{sqlite::SqliteRow, FromRow, SqlitePool};

const LIST_GROUPS_SQL: &str =
    "SELECT id, name, icon, is_hidden, sort_order, created_at, updated_at FROM clipboard_groups \
     ORDER BY sort_order ASC, created_at ASC";

/// Raw group row, decoded with the caller's existing timestamp codec.
/// It is intentionally not a Serde response model.
///
/// ```compile_fail
/// use paste3000_core::group_read::GroupReadRow;
/// fn direct_export(row: &GroupReadRow<String>) {
///     let _ = serde_json::to_value(row);
/// }
/// ```
#[derive(FromRow)]
pub struct GroupReadRow<Timestamp> {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub is_hidden: bool,
    pub sort_order: i64,
    pub created_at: Timestamp,
    pub updated_at: Timestamp,
}

/// Preserve the existing full projection and sort order, including hidden groups.
pub async fn fetch_groups<Timestamp>(
    pool: &SqlitePool,
) -> Result<Vec<GroupReadRow<Timestamp>>, sqlx::Error>
where
    GroupReadRow<Timestamp>: for<'r> FromRow<'r, SqliteRow> + Send + Unpin,
{
    sqlx::query_as::<_, GroupReadRow<Timestamp>>(LIST_GROUPS_SQL)
        .fetch_all(pool)
        .await
}

/// Return the nullable maximum unchanged. The caller handles empty or negative
/// orders using its existing arithmetic; SQLx errors propagate unchanged.
pub async fn max_group_sort_order(pool: &SqlitePool) -> Result<Option<i64>, sqlx::Error> {
    let row: (Option<i64>,) = sqlx::query_as("SELECT MAX(sort_order) FROM clipboard_groups")
        .fetch_one(pool)
        .await?;
    Ok(row.0)
}

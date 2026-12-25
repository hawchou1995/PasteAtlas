//! Internal metadata mutations on a caller-owned SQLite pool.
//!
//! Callers must retain their own authorization, policy, and notification
//! boundaries. These are the existing single-statement operations: no schema,
//! timestamp, transaction management, or arbitrary SQL interface is provided.

use sqlx::SqlitePool;

/// Toggle favorite and return its new value. A missing item is RowNotFound.
pub async fn toggle_item_favorite(pool: &SqlitePool, id: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "UPDATE clipboard_items SET is_favorite = NOT is_favorite WHERE id = ? RETURNING is_favorite",
    )
    .bind(id)
    .fetch_one(pool)
    .await
}

/// Mark favorite idempotently. As before, zero matched rows is success.
pub async fn mark_item_favorite(pool: &SqlitePool, id: &str) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE clipboard_items SET is_favorite = 1 WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// Toggle pin and return its new value. A missing item is RowNotFound.
pub async fn toggle_item_pinned(pool: &SqlitePool, id: &str) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(
        "UPDATE clipboard_items SET is_pinned = NOT is_pinned WHERE id = ? RETURNING is_pinned",
    )
    .bind(id)
    .fetch_one(pool)
    .await
}

/// Assign or clear a group. Zero matched rows is success; FK rules are
/// enforced by the existing caller-owned database connection configuration.
pub async fn update_item_group(
    pool: &SqlitePool,
    id: &str,
    group_id: Option<&str>,
) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE clipboard_items SET group_id = ? WHERE id = ?")
        .bind(group_id)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

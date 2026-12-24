//! Opt-in repair of redundant HTML in existing records. Preserve IDs, metadata,
//! search text and original HTML; never merge or delete history.
use anyhow::Context;
use sqlx::SqlitePool;

use crate::clipboard::{detect_text_sub_kind, redundant_html};
use crate::core::Result;
use crate::db::{items::content_hash, models::ClipboardKind};

pub async fn repair(pool: &SqlitePool, apply: bool) -> Result<u64> {
    let mut tx = pool.begin().await.context("begin HTML history repair")?;
    let mut count = 0;
    let mut cursor = String::new();
    loop {
        let rows = sqlx::query_as::<_, (String, String, String, String, Option<i64>)>(
            "SELECT id, content, search_text, content_hash, size FROM clipboard_items
             WHERE id > ? AND kind = 'text' AND sub_kind = 'html' AND is_sensitive = 0
             AND search_text IS NOT NULL AND NOT EXISTS (
               SELECT 1 FROM clipboard_html_repairs WHERE item_id = clipboard_items.id
             ) ORDER BY id LIMIT 16",
        ).bind(&cursor).fetch_all(&mut *tx).await.context("scan HTML history")?;
        if rows.is_empty() { break; }
        for (id, html, plain, old_hash, old_size) in rows {
            cursor = id.clone();
            if plain.trim().is_empty() || !redundant_html(&html, &plain) { continue; }
            if apply {
                let hash = content_hash(ClipboardKind::Text, &plain);
                sqlx::query("INSERT INTO clipboard_html_repairs VALUES (?, ?, ?, ?, ?)")
                    .bind(&id).bind(&html).bind(&old_hash).bind(old_size).bind(&hash)
                    .execute(&mut *tx).await.context("save original HTML")?;
                sqlx::query("UPDATE clipboard_items SET content = ?, content_hash = ?, sub_kind = ?, size = ? WHERE id = ?")
                    .bind(&plain).bind(&hash).bind(detect_text_sub_kind(&plain)).bind(plain.len() as i64).bind(&id)
                    .execute(&mut *tx).await.context("repair HTML history item")?;
            }
            count += 1;
        }
    }
    tx.commit().await.context("finish HTML history repair")?;
    Ok(count)
}

pub async fn undo(pool: &SqlitePool, apply: bool) -> Result<u64> {
    let mut tx = pool.begin().await.context("begin HTML history undo")?;
    // Do not overwrite an item that changed since repair.
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM clipboard_html_repairs AS backup
        JOIN clipboard_items AS item ON item.id = backup.item_id
        WHERE item.content_hash = backup.repaired_hash AND item.is_sensitive = 0")
        .fetch_one(&mut *tx).await.context("count restorable HTML items")?;
    if apply {
        sqlx::query("UPDATE clipboard_items SET sub_kind = 'html',
            content = (SELECT original_content FROM clipboard_html_repairs WHERE item_id = clipboard_items.id),
            content_hash = (SELECT original_hash FROM clipboard_html_repairs WHERE item_id = clipboard_items.id),
            size = (SELECT original_size FROM clipboard_html_repairs WHERE item_id = clipboard_items.id)
            WHERE is_sensitive = 0 AND EXISTS (SELECT 1 FROM clipboard_html_repairs
                WHERE item_id = clipboard_items.id AND repaired_hash = clipboard_items.content_hash)")
            .execute(&mut *tx).await.context("restore original HTML")?;
        sqlx::query("DELETE FROM clipboard_html_repairs WHERE EXISTS (
            SELECT 1 FROM clipboard_items WHERE id = item_id AND sub_kind = 'html' AND content_hash = original_hash
        )").execute(&mut *tx).await.context("clear restored HTML backups")?;
    }
    tx.commit().await.context("finish HTML history undo")?;
    Ok(count as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::test_support::memory_pool;

    #[tokio::test]
    async fn repair_preview_apply_and_undo_preserve_history() {
        let pool = memory_pool().await;
        for (id, content, plain, sensitive) in [
            ("a", "<span>普通文字</span>", "普通文字", false),
            ("b", "<b>真正富文本</b>", "真正富文本", false),
            ("c", "<span>虚构敏感文字</span>", "虚构敏感文字", true),
        ] {
            sqlx::query("INSERT INTO clipboard_items (id, kind, sub_kind, content, content_hash, search_text, summary, size, platform, is_sensitive, is_favorite, note, created_at, updated_at)
                VALUES (?, 'text', 'html', ?, ?, ?, ?, ?, 'windows', ?, 1, 'test note', '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')")
                .bind(id).bind(content).bind(content_hash(ClipboardKind::Text, content))
                .bind(plain).bind(plain).bind(content.len() as i64).bind(sensitive)
                .execute(&pool).await.unwrap();
        }
        assert_eq!(repair(&pool, false).await.unwrap(), 1);
        let before: String = sqlx::query_scalar("SELECT sub_kind FROM clipboard_items WHERE id='a'").fetch_one(&pool).await.unwrap();
        assert_eq!(before, "html");
        assert_eq!(repair(&pool, true).await.unwrap(), 1);
        assert_eq!(repair(&pool, true).await.unwrap(), 0);
        let item: (String, Option<String>, i64, String) = sqlx::query_as("SELECT content, sub_kind, is_favorite, note FROM clipboard_items WHERE id='a'").fetch_one(&pool).await.unwrap();
        assert_eq!(item, ("普通文字".to_owned(), None, 1, "test note".to_owned()));
        let html_count: i64 = sqlx::query_scalar("SELECT count(*) FROM clipboard_items WHERE sub_kind='html'").fetch_one(&pool).await.unwrap();
        assert_eq!(html_count, 2);
        assert_eq!(undo(&pool, false).await.unwrap(), 1);
        // A later modification must not be overwritten by undo.
        let repaired_hash: String = sqlx::query_scalar("SELECT content_hash FROM clipboard_items WHERE id='a'")
            .fetch_one(&pool).await.unwrap();
        sqlx::query("UPDATE clipboard_items SET content_hash='changed' WHERE id='a'")
            .execute(&pool).await.unwrap();
        assert_eq!(undo(&pool, true).await.unwrap(), 0);
        sqlx::query("UPDATE clipboard_items SET content_hash=? WHERE id='a'")
            .bind(repaired_hash).execute(&pool).await.unwrap();
        assert_eq!(undo(&pool, true).await.unwrap(), 1);
        let restored: String = sqlx::query_scalar("SELECT content FROM clipboard_items WHERE id='a'").fetch_one(&pool).await.unwrap();
        assert_eq!(restored, "<span>普通文字</span>");
        assert_eq!(undo(&pool, true).await.unwrap(), 0);
    }
}

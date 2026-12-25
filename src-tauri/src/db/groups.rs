use anyhow::Context;
use sqlx::SqlitePool;

use crate::core::Result;
use crate::db::models::ClipboardGroup;

use paste3000_core::group_read::{fetch_groups, max_group_sort_order};

/// 列出全部分组，按 `sort_order` 升序（同序时按 `created_at` 兜底，保证顺序稳定）。
pub async fn list_groups(pool: &SqlitePool) -> Result<Vec<ClipboardGroup>> {
    let groups = fetch_groups::<chrono::DateTime<chrono::Utc>>(pool)
        .await
        .context("failed to list clipboard groups")?;
    Ok(groups
        .into_iter()
        .map(|row| ClipboardGroup {
            id: row.id,
            name: row.name,
            icon: row.icon,
            is_hidden: row.is_hidden,
            sort_order: row.sort_order,
            created_at: row.created_at,
            updated_at: row.updated_at,
        })
        .collect())
}

/// 读取下一条自定义分组的排序值。
pub async fn next_group_sort_order(pool: &SqlitePool) -> Result<i64> {
    let max = max_group_sort_order(pool)
        .await
        .context("failed to read max clipboard group sort order")?;

    Ok(max.unwrap_or(-1) + 1)
}

/// 新建分组。
pub async fn insert_group(pool: &SqlitePool, group: &ClipboardGroup) -> Result<()> {
    sqlx::query(
        "INSERT INTO clipboard_groups (id, name, icon, is_hidden, sort_order, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(group.id.as_str())
    .bind(group.name.as_str())
    .bind(group.icon.as_str())
    .bind(group.is_hidden)
    .bind(group.sort_order)
    .bind(group.created_at)
    .bind(group.updated_at)
    .execute(pool)
    .await
    .context("failed to insert clipboard group")?;
    Ok(())
}

/// 更新分组基础信息。
pub async fn update_group(
    pool: &SqlitePool,
    id: &str,
    name: &str,
    icon: &str,
    is_hidden: bool,
) -> Result<()> {
    let now = chrono::Utc::now();
    sqlx::query(
        "UPDATE clipboard_groups SET name = ?, icon = ?, is_hidden = ?, updated_at = ? WHERE id = ?",
    )
        .bind(name)
        .bind(icon)
        .bind(is_hidden)
        .bind(now)
        .bind(id)
        .execute(pool)
        .await
        .context("failed to update clipboard group")?;
    Ok(())
}

/// 批量更新分组排序和隐藏状态。
pub async fn update_group_layout(
    pool: &SqlitePool,
    ordered_ids: &[String],
    visible_ids: &[String],
) -> Result<()> {
    let now = chrono::Utc::now();
    let visible_set: std::collections::HashSet<&str> =
        visible_ids.iter().map(String::as_str).collect();

    for (index, id) in ordered_ids.iter().enumerate() {
        sqlx::query(
            "UPDATE clipboard_groups SET sort_order = ?, is_hidden = ?, updated_at = ? WHERE id = ?",
        )
        .bind(index as i64)
        .bind(!visible_set.contains(id.as_str()))
        .bind(now)
        .bind(id)
        .execute(pool)
        .await
        .context("failed to update clipboard group layout")?;
    }

    Ok(())
}

/// 删除分组；其下记录的 `group_id` 由外键 `ON DELETE SET NULL` 自动置空（已启用 `foreign_keys`）。
pub async fn delete_group(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query("DELETE FROM clipboard_groups WHERE id = ?")
        .bind(id)
        .execute(pool)
        .await
        .context("failed to delete clipboard group")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::items::{content_hash, find_item_by_id, insert_item};
    use crate::db::models::{ClipboardItem, ClipboardKind, Platform};
    use crate::db::test_support::memory_pool;
    use chrono::DateTime;

    fn sample_group(id: &str, sort_order: i64) -> ClipboardGroup {
        let ts = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        ClipboardGroup {
            id: id.to_owned(),
            name: format!("name-{id}"),
            icon: "i-lets-icons:folder".to_owned(),
            is_hidden: false,
            sort_order,
            created_at: ts,
            updated_at: ts,
        }
    }

    fn ids(groups: &[ClipboardGroup]) -> Vec<&str> {
        groups.iter().map(|group| group.id.as_str()).collect()
    }

    #[tokio::test]
    async fn insert_and_list_orders_by_sort_order() {
        let pool = memory_pool().await;
        insert_group(&pool, &sample_group("b", 2)).await.unwrap();
        insert_group(&pool, &sample_group("a", 1)).await.unwrap();
        insert_group(&pool, &sample_group("c", 3)).await.unwrap();

        assert_eq!(ids(&list_groups(&pool).await.unwrap()), ["a", "b", "c"]);
    }

    #[tokio::test]
    async fn list_breaks_sort_order_ties_by_created_at() {
        let pool = memory_pool().await;
        let mut first = sample_group("first", 0);
        first.created_at = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        let mut second = sample_group("second", 0);
        second.created_at = DateTime::from_timestamp(1_700_000_010, 0).unwrap();
        insert_group(&pool, &second).await.unwrap();
        insert_group(&pool, &first).await.unwrap();

        assert_eq!(ids(&list_groups(&pool).await.unwrap()), ["first", "second"]);
    }

    #[tokio::test]
    async fn group_read_baseline_preserves_projection_order_and_next_sort_order() {
        let pool = memory_pool().await;
        assert!(list_groups(&pool).await.unwrap().is_empty());
        assert_eq!(next_group_sort_order(&pool).await.unwrap(), 0);

        let mut first = sample_group("first", -4);
        first.name = "synthetic's hidden group".to_owned();
        first.icon = "i-lets-icons:star".to_owned();
        first.is_hidden = true;
        first.created_at = DateTime::from_timestamp(1_700_000_001, 0).unwrap();
        first.updated_at = DateTime::from_timestamp(1_700_000_003, 0).unwrap();
        let mut second = sample_group("second", -4);
        second.created_at = DateTime::from_timestamp(1_700_000_002, 0).unwrap();
        let third = sample_group("third", -2);

        insert_group(&pool, &second).await.unwrap();
        assert_eq!(next_group_sort_order(&pool).await.unwrap(), -3);
        insert_group(&pool, &third).await.unwrap();
        insert_group(&pool, &first).await.unwrap();
        let groups = list_groups(&pool).await.unwrap();
        assert_eq!(ids(&groups), ["first", "second", "third"]);
        for (actual, expected) in groups.iter().zip([&first, &second, &third]) {
            assert_eq!(actual.id, expected.id);
            assert_eq!(actual.name, expected.name);
            assert_eq!(actual.icon, expected.icon);
            assert_eq!(actual.is_hidden, expected.is_hidden);
            assert_eq!(actual.sort_order, expected.sort_order);
            assert_eq!(actual.created_at, expected.created_at);
            assert_eq!(actual.updated_at, expected.updated_at);
        }
        assert_eq!(next_group_sort_order(&pool).await.unwrap(), -1);
    }

    #[tokio::test]
    async fn group_read_baseline_preserves_closed_pool_error_context() {
        let pool = memory_pool().await;
        pool.close().await;
        for (error, context) in [
            (list_groups(&pool).await.unwrap_err(), "failed to list clipboard groups"),
            (next_group_sort_order(&pool).await.unwrap_err(), "failed to read max clipboard group sort order"),
        ] {
            assert_eq!(error.to_string(), context);
            match error {
                crate::core::AppError::Other(error) => {
                    assert!(matches!(error.downcast_ref::<sqlx::Error>(), Some(sqlx::Error::PoolClosed)));
                }
                _ => panic!("expected SQLx pool error with host context"),
            }
        }
    }

    #[tokio::test]
    async fn update_group_updates_metadata() {
        let pool = memory_pool().await;
        insert_group(&pool, &sample_group("g", 0)).await.unwrap();

        update_group(&pool, "g", "renamed", "i-lets-icons:star", true)
            .await
            .unwrap();

        let group = list_groups(&pool).await.unwrap().remove(0);
        assert_eq!(group.name, "renamed");
        assert_eq!(group.icon, "i-lets-icons:star");
        assert!(group.is_hidden);
    }

    #[tokio::test]
    async fn update_group_layout_reorders_and_hides_groups() {
        let pool = memory_pool().await;
        insert_group(&pool, &sample_group("a", 0)).await.unwrap();
        insert_group(&pool, &sample_group("b", 1)).await.unwrap();
        insert_group(&pool, &sample_group("c", 2)).await.unwrap();

        update_group_layout(
            &pool,
            &["c".to_owned(), "a".to_owned(), "b".to_owned()],
            &["a".to_owned(), "c".to_owned()],
        )
        .await
        .unwrap();

        let groups = list_groups(&pool).await.unwrap();
        assert_eq!(ids(&groups), ["c", "a", "b"]);
        assert!(!groups[0].is_hidden);
        assert!(!groups[1].is_hidden);
        assert!(groups[2].is_hidden);
    }

    #[tokio::test]
    async fn delete_group_removes_it_and_nulls_item_group_id() {
        let pool = memory_pool().await;
        insert_group(&pool, &sample_group("g", 0)).await.unwrap();

        let ts = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        let item = ClipboardItem {
            id: "i".to_owned(),
            kind: ClipboardKind::Text,
            sub_kind: None,
            group_id: Some("g".to_owned()),
            source_app_id: None,
            content: "content".to_owned(),
            content_hash: content_hash(ClipboardKind::Text, "content"),
            search_text: None,
            summary: None,
            file_types: None,
            size: None,
            width: None,
            height: None,
            use_count: 1,
            is_favorite: false,
            is_pinned: false,
            is_sensitive: false,
            platform: Platform::Macos,
            note: None,
            created_at: ts,
            updated_at: ts,
            source_app_name: None,
            source_app_icon_file: None,
            source_app_icon_path: None,
            image_thumbnail_path: None,
            file_entries: None,
            files_preview_kind: None,
            available_actions: Vec::new(),
            color_preview: None,
            display_created_at: String::new(),
        };
        insert_item(&pool, &item).await.unwrap();

        delete_group(&pool, "g").await.unwrap();

        assert!(list_groups(&pool).await.unwrap().is_empty());
        // 外键 ON DELETE SET NULL：分组删除后记录仍在，但 group_id 被置空。
        let item = find_item_by_id(&pool, "i").await.unwrap().unwrap();
        assert_eq!(item.group_id, None);
    }
}

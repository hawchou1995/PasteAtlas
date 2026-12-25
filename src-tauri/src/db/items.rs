use anyhow::Context;
use blake3::Hasher;
use chrono::Utc;
use sqlx::{Executor, QueryBuilder, Sqlite, SqlitePool};

use crate::core::Result;
use crate::db::models::{ClipboardItem, ClipboardItemQuery, ClipboardKind};
#[cfg(test)]
use crate::db::models::{ClipboardGroupFilter, ClipboardItemSort};
use paste3000_core::history_metadata;
use paste3000_core::history_query::PreparedHistoryQuery;
use paste3000_core::history_read::{count_history_list, fetch_history_list_page, find_history_list_item};

const SELECT_ITEM: &str = "SELECT id, kind, sub_kind, group_id, source_app_id, content, \
     content_hash, search_text, summary, file_types, size, width, height, use_count, is_favorite, is_pinned, \
     is_sensitive, platform, note, created_at, updated_at FROM clipboard_items";

/// 入库去重的结果：`id` 为生效行的主键（命中时是已有行，未命中时是新插入行），
/// `deduplicated` 表示是否命中了已有内容（命中则只 `use_count + 1` 未插入新行）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpsertResult {
    pub id: String,
    pub deduplicated: bool,
}

/// 计算去重指纹：`blake3("<kind>:<content>")`。
/// 加 `kind` 前缀，避免 text 与 files 恰好同串内容被误判为重复。
/// text 直接哈希内容串即可；image/files 的 `content` 是落盘引用/路径，
/// 调用方持有原始字节时可改为对原始内容字节哈希后写入 `content_hash`。
pub fn content_hash(kind: ClipboardKind, content: &str) -> String {
    let mut hasher = Hasher::new();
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

/// 入库主入口：按 `item.content_hash` 去重。
/// 命中已有记录 → 复用 [`increment_item_use_count`] 累加并刷新 `updated_at`，不插入新行；
/// 未命中 → 调用 [`insert_item`] 插入。返回生效行 id 与是否去重。
pub async fn upsert_item(pool: &SqlitePool, item: &ClipboardItem) -> Result<UpsertResult> {
    upsert_item_with_groups(pool, item, std::iter::empty()).await
}

/// Deduplicate before matching rules. Only the ID is needed, so long existing text
/// never has to be loaded to increment its use count.
pub async fn upsert_item_with_groups<'a>(
    pool: &SqlitePool,
    item: &ClipboardItem,
    candidates: impl Iterator<Item = &'a str> + Send,
) -> Result<UpsertResult> {
    // Existing content needs one atomic write, without fetching long clipboard data.
    if let Some(id) = bump_duplicate(pool, &item.content_hash).await? {
        return Ok(UpsertResult { id, deduplicated: true });
    }

    // Reserve SQLite's writer lock before rechecking the missing hash. A
    // concurrent capture/import cannot insert the same hash between this
    // check and our insert. Historical duplicate rows remain unchanged.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await.context("begin clipboard capture")?;
    if let Some(id) = bump_duplicate(&mut *tx, &item.content_hash).await? {
        tx.commit().await.context("commit clipboard capture")?;
        return Ok(UpsertResult { id, deduplicated: true });
    }
    if item.kind == ClipboardKind::Text && item.group_id.is_none() && !item.is_sensitive {
        for id in candidates {
            match sqlx::query_scalar::<_, String>("SELECT id FROM clipboard_groups WHERE id = ?")
                .bind(id).fetch_optional(&mut *tx).await
            {
                Ok(Some(group)) => {
                    let mut grouped = item.clone();
                    grouped.group_id = Some(group);
                    if insert_item(&mut *tx, &grouped).await.is_ok() {
                        tx.commit().await.context("commit clipboard capture")?;
                        return Ok(UpsertResult { id: item.id.clone(), deduplicated: false });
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
    tx.commit().await.context("commit clipboard capture")?;
    Ok(UpsertResult { id: item.id.clone(), deduplicated: false })
}

async fn bump_duplicate<'e>(
    executor: impl Executor<'e, Database = Sqlite>,
    hash: &'e str,
) -> Result<Option<String>> {
    let id = sqlx::query_scalar(
        "UPDATE clipboard_items SET use_count = use_count + 1, updated_at = ?
         WHERE id = (SELECT id FROM clipboard_items WHERE content_hash = ? ORDER BY created_at DESC LIMIT 1)
         RETURNING id",
    )
    .bind(Utc::now())
    .bind(hash)
    .fetch_optional(executor)
    .await
    .context("update duplicate clipboard item")?;
    Ok(id)
}

/// 按 `content_hash` 查最近一条同内容记录（命中 `idx_clipboard_items_content_hash` 索引）。
pub async fn find_item_by_content_hash(
    pool: &SqlitePool,
    hash: &str,
) -> Result<Option<ClipboardItem>> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(SELECT_ITEM);
    qb.push(" WHERE content_hash = ")
        .push_bind(hash.to_owned())
        .push(" ORDER BY created_at DESC LIMIT 1");

    let item = qb
        .build_query_as::<ClipboardItem>()
        .fetch_optional(pool)
        .await
        .context("failed to find clipboard item by content_hash")?;
    Ok(item)
}

/// 插入一条剪贴板记录（不做去重；去重请走 [`upsert_item`]）。
pub async fn insert_item<'e>(executor: impl Executor<'e, Database = Sqlite>, item: &'e ClipboardItem) -> Result<()> {
    sqlx::query(
        "INSERT INTO clipboard_items \
         (id, kind, sub_kind, group_id, source_app_id, content, content_hash, search_text, \
          summary, file_types, size, width, height, use_count, is_favorite, is_pinned, is_sensitive, platform, note, \
          created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(item.id.as_str())
    .bind(item.kind)
    .bind(item.sub_kind)
    .bind(item.group_id.as_deref())
    .bind(item.source_app_id.as_deref())
    .bind(item.content.as_str())
    .bind(item.content_hash.as_str())
    .bind(item.search_text.as_deref())
    .bind(item.summary.as_deref())
    .bind(item.file_types.as_deref())
    .bind(item.size)
    .bind(item.width)
    .bind(item.height)
    .bind(item.use_count)
    .bind(item.is_favorite)
    .bind(item.is_pinned)
    .bind(item.is_sensitive)
    .bind(item.platform)
    .bind(item.note.as_deref())
    .bind(item.created_at)
    .bind(item.updated_at)
    .execute(executor)
    .await
    .context("failed to insert clipboard item")?;
    Ok(())
}

/// Persist a local OCR result only for its still-existing eligible image.
pub(crate) async fn save_image_ocr_text(pool: &SqlitePool, id: &str, hash: &str, text: &str) -> Result<bool> {
    let updated = sqlx::query("UPDATE clipboard_items SET search_text = ? WHERE id = ? AND kind = 'image' AND content_hash = ? AND is_sensitive = 0 AND search_text IS NULL")
        .bind(text).bind(id).bind(hash).execute(pool).await
        .context("failed to save image OCR index")?;
    Ok(updated.rows_affected() == 1)
}

/// Explicit successful retry updates only the expected previous OCR value.
pub(crate) async fn replace_image_ocr_text(pool: &SqlitePool, id: &str, hash: &str, expected: Option<&str>, replacement: Option<&str>) -> Result<bool> {
    let updated = sqlx::query("UPDATE clipboard_items SET search_text = ? WHERE id = ? AND kind = 'image' AND content_hash = ? AND is_sensitive = 0 AND search_text IS ?")
        .bind(replacement).bind(id).bind(hash).bind(expected).execute(pool).await
        .context("failed to replace image OCR index")?;
    Ok(updated.rows_affected() == 1)
}
/// 仅返回项的轻量查询：生产路径走 [`query_items_page`]（顺带返回 total），
/// 本函数留给单元测试做断言。
#[cfg(test)]
pub async fn query_items(pool: &SqlitePool, q: &ClipboardItemQuery) -> Result<Vec<ClipboardItem>> {
    let prepared = PreparedHistoryQuery::new(q);
    fetch_items(pool, &prepared).await
}

/// 列表 + 总数一次返回，供命令层组装 [`ClipboardItemPage`]：
/// 一次 IPC 拿到「本页项 / 当前过滤下的总数 / 是否还有下一页」。
/// `keyword` 按字符长度分流：≥3 走 FTS5（trigram 分词），1–2 走 `LIKE '%kw%'`
/// （兜底短词；trigram 索引最短 3 字符，对 1–2 字符词永远 0 命中）。
pub async fn query_items_page(
    pool: &SqlitePool,
    q: &ClipboardItemQuery,
) -> Result<(Vec<ClipboardItem>, i64)> {
    let prepared = PreparedHistoryQuery::new(q);
    let items = fetch_items(pool, &prepared).await?;
    let total = fetch_items_count(pool, &prepared).await?;
    Ok((items, total))
}

/// 按 `id` 查找单条记录，不存在时返回 `None`。
pub async fn find_item_by_id(pool: &SqlitePool, id: &str) -> Result<Option<ClipboardItem>> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new(SELECT_ITEM);
    qb.push(" WHERE id = ").push_bind(id.to_owned());

    let item = qb
        .build_query_as::<ClipboardItem>()
        .fetch_optional(pool)
        .await
        .context("failed to find clipboard item by id")?;
    Ok(item)
}

/// 按 `id` 查找单条记录的「列表视图」副本——与 [`fetch_items`] 共享同款列表 SQL 裁剪：
/// text 类型条目的 `content` / `search_text` 一律置空，由前端用 `summary` 渲染。
/// 供前端响应 `clipboard://updated` 事件时按 id 拉取使用，避免事件驱动刷新整页 refetch
/// 时回传整段 HTML/RTF。需要完整 `content` 的写回 / 预览路径请走 [`find_item_by_id`]。
pub async fn find_item_for_list_by_id(
    pool: &SqlitePool,
    id: &str,
) -> Result<Option<ClipboardItem>> {
    let item = find_history_list_item::<chrono::DateTime<Utc>>(pool, id)
        .await
        .context("failed to find clipboard item (list view) by id")?;
    Ok(item.map(ClipboardItem::from))
}

/// 翻转 `is_favorite`（收藏 / 取消收藏），返回翻转后的新状态。
pub async fn toggle_item_favorite(pool: &SqlitePool, id: &str) -> Result<bool> {
    let new_value = history_metadata::toggle_item_favorite(pool, id)
        .await
        .context("failed to toggle clipboard item favorite")?;
    Ok(new_value)
}

/// 幂等地将 `is_favorite` 置为 true（已收藏的无变化）。auto-favorite 场景用。
pub async fn mark_item_favorite(pool: &SqlitePool, id: &str) -> Result<()> {
    history_metadata::mark_item_favorite(pool, id)
        .await
        .context("failed to mark clipboard item favorite")?;
    Ok(())
}

/// 翻转 `is_pinned`（置顶 / 取消置顶），返回翻转后的新状态。
pub async fn toggle_item_pinned(pool: &SqlitePool, id: &str) -> Result<bool> {
    let new_value = history_metadata::toggle_item_pinned(pool, id)
        .await
        .context("failed to toggle clipboard item pinned")?;
    Ok(new_value)
}

/// 更新备注，传 `None` 清空备注。
pub async fn update_item_note(pool: &SqlitePool, id: &str, note: Option<&str>) -> Result<()> {
    sqlx::query("UPDATE clipboard_items SET note = ? WHERE id = ?")
        .bind(note)
        .bind(id)
        .execute(pool)
        .await
        .context("failed to update clipboard item note")?;
    Ok(())
}

/// 更新条目所属分组；不刷新 `updated_at`，避免污染最近使用排序。
pub async fn update_item_group(pool: &SqlitePool, id: &str, group_id: Option<&str>) -> Result<()> {
    history_metadata::update_item_group(pool, id, group_id)
        .await
        .context("failed to update clipboard item group")?;
    Ok(())
}

/// `use_count + 1` 并刷新 `updated_at`（命中去重时复用）。
pub async fn increment_item_use_count(pool: &SqlitePool, id: &str) -> Result<()> {
    sqlx::query(
        "UPDATE clipboard_items SET use_count = use_count + 1, updated_at = ? WHERE id = ?",
    )
    .bind(Utc::now())
    .bind(id)
    .execute(pool)
    .await
    .context("failed to increment clipboard item use_count")?;
    Ok(())
}

/// 删除单条记录。若删除的是图片记录，返回其落盘文件名（`<hash>.png`），供调用方删图；
/// 否则返回 `None`。记录不存在时也返回 `None`。
///
/// image 去重指纹源自 PNG 字节、落盘文件名即字节哈希，故库里同图至多一行，
/// 删行后该文件必为孤儿，调用方可直接删，无需引用计数。
pub async fn delete_item(pool: &SqlitePool, id: &str) -> Result<Option<String>> {
    let row = sqlx::query_as::<_, (ClipboardKind, String)>(
        "DELETE FROM clipboard_items WHERE id = ? RETURNING kind, content",
    )
    .bind(id)
    .fetch_optional(pool)
    .await
    .context("failed to delete clipboard item")?;
    Ok(row.and_then(|(kind, content)| image_file_name(kind, content)))
}

/// 取被删行里需要连带删除的图片文件名：kind 为 image 时 `content` 即文件名，否则 `None`。
fn image_file_name(kind: ClipboardKind, content: String) -> Option<String> {
    (kind == ClipboardKind::Image).then_some(content)
}

/// 批量删除，返回实际删除行数；`ids` 为空时不发查询。
#[allow(dead_code)]
pub async fn delete_items(pool: &SqlitePool, ids: &[String]) -> Result<u64> {
    if ids.is_empty() {
        return Ok(0);
    }

    let mut qb: QueryBuilder<Sqlite> =
        QueryBuilder::new("DELETE FROM clipboard_items WHERE id IN (");
    let mut separated = qb.separated(", ");
    for id in ids {
        separated.push_bind(id);
    }
    qb.push(")");

    let result = qb
        .build()
        .execute(pool)
        .await
        .context("failed to delete clipboard items")?;
    Ok(result.rows_affected())
}

/// 历史清理的结果：删除行数 + 其中图片记录的落盘文件名（供调用方删图）。
#[derive(Debug, Default)]
pub struct CleanupOutcome {
    pub removed: u64,
    pub image_files: Vec<String>,
}

/// 历史清理：按「时间下限」和「最大条数」删除条目；置顶 / 收藏项一律保留。
/// 返回删除行数与被删图片的文件名。`older_than = None` 跳过时长清理；`max_count = None` 或 `Some(0)` 跳过条数清理。
pub async fn cleanup_history(
    pool: &SqlitePool,
    older_than: Option<chrono::DateTime<chrono::Utc>>,
    max_count: Option<u32>,
) -> Result<CleanupOutcome> {
    let mut outcome = CleanupOutcome::default();

    if let Some(cutoff) = older_than {
        let rows = sqlx::query_as::<_, (ClipboardKind, String)>(
            "DELETE FROM clipboard_items \
             WHERE is_pinned = 0 AND is_favorite = 0 AND created_at < ? \
             RETURNING kind, content",
        )
        .bind(cutoff)
        .fetch_all(pool)
        .await
        .context("failed to cleanup clipboard items by retention")?;
        absorb_deleted(&mut outcome, rows);
    }

    if let Some(max) = max_count.filter(|n| *n > 0) {
        // 仅在非置顶 / 非收藏集合内按 created_at DESC 保留前 max 条，多余的删除。
        // SQLite 中 `LIMIT -1 OFFSET n` 表示「跳过前 n 条，剩下全要」。
        let rows = sqlx::query_as::<_, (ClipboardKind, String)>(
            "DELETE FROM clipboard_items WHERE id IN ( \
                 SELECT id FROM clipboard_items \
                 WHERE is_pinned = 0 AND is_favorite = 0 \
                 ORDER BY created_at DESC \
                 LIMIT -1 OFFSET ? \
             ) \
             RETURNING kind, content",
        )
        .bind(max as i64)
        .fetch_all(pool)
        .await
        .context("failed to cleanup clipboard items by max_count")?;
        absorb_deleted(&mut outcome, rows);
    }

    Ok(outcome)
}

/// 把一批被删行计入 outcome：累加行数，并收集其中的图片文件名。
fn absorb_deleted(outcome: &mut CleanupOutcome, rows: Vec<(ClipboardKind, String)>) {
    outcome.removed += rows.len() as u64;
    outcome.image_files.extend(
        rows.into_iter()
            .filter_map(|(kind, content)| image_file_name(kind, content)),
    );
}

/// 清空记录，返回删除行数与被删图片文件名；未显式删除的收藏 / 置顶项会保留。
pub async fn clear_items(
    pool: &SqlitePool,
    delete_favorites: bool,
    delete_pinned: bool,
) -> Result<CleanupOutcome> {
    let mut qb: QueryBuilder<Sqlite> = QueryBuilder::new("DELETE FROM clipboard_items");

    let mut has_condition = false;
    if !delete_favorites {
        qb.push(" WHERE is_favorite = 0");
        has_condition = true;
    }
    if !delete_pinned {
        qb.push(if has_condition { " AND " } else { " WHERE " });
        qb.push("is_pinned = 0");
    }
    qb.push(" RETURNING kind, content");

    let rows = qb
        .build_query_as::<(ClipboardKind, String)>()
        .fetch_all(pool)
        .await
        .context("failed to clear clipboard items")?;

    let mut outcome = CleanupOutcome::default();
    absorb_deleted(&mut outcome, rows);
    Ok(outcome)
}

/// The shared read service executes the original list projection. The host
/// retains its IPC row mapping, authorization boundary and error context.
async fn fetch_items(
    pool: &SqlitePool,
    prepared: &PreparedHistoryQuery<'_>,
) -> Result<Vec<ClipboardItem>> {
    let rows = fetch_history_list_page::<chrono::DateTime<Utc>>(pool, prepared)
        .await
        .context("failed to query clipboard items")?;
    Ok(rows.into_iter().map(ClipboardItem::from).collect())
}

async fn fetch_items_count(
    pool: &SqlitePool,
    prepared: &PreparedHistoryQuery<'_>,
) -> Result<i64> {
    let total = count_history_list(pool, prepared)
        .await
        .context("failed to count filtered clipboard items")?;
    Ok(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::groups::insert_group;
    use crate::db::models::{ClipboardGroup, ClipboardKind, Platform};
    use crate::db::test_support::memory_pool;
    use chrono::DateTime;

    mod native_fixture {
        include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../crates/paste-core/tests/support/native_fixture.rs"));
    }

    #[tokio::test]
    async fn native_readonly_fixture_matches_existing_host_query() {
        for count in native_fixture::COUNTS {
            let pool = memory_pool().await;
            native_fixture::seed(&pool, count).await.unwrap();
            for query in native_fixture::cases() {
                let (actual, total) = query_items_page(&pool, &query).await.unwrap();
                let (expected, expected_total) = native_fixture::expected(count, &query);
                assert_eq!(ids(&actual), expected.iter().map(String::as_str).collect::<Vec<_>>());
                assert_eq!(total, expected_total);
            }
            let groups = crate::db::groups::list_groups(&pool).await.unwrap();
            assert_eq!(groups.iter().map(|g| (g.id.as_str(), g.is_hidden)).collect::<Vec<_>>(),
                [("visible", false), ("hidden", true)]);
            pool.close().await;
        }
    }

    fn sample_item(id: &str) -> ClipboardItem {
        let ts = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        let content = format!("content-{id}");
        ClipboardItem {
            id: id.to_owned(),
            kind: ClipboardKind::Text,
            sub_kind: None,
            group_id: None,
            source_app_id: None,
            content_hash: content_hash(ClipboardKind::Text, &content),
            content,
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
        }
    }

    fn ids(items: &[ClipboardItem]) -> Vec<&str> {
        items.iter().map(|item| item.id.as_str()).collect()
    }

    fn metadata_sqlx_error(error: &crate::core::AppError) -> Option<&sqlx::Error> {
        match error {
            crate::core::AppError::Other(error) => error.downcast_ref::<sqlx::Error>(),
            _ => None,
        }
    }

    #[tokio::test]
    async fn history_metadata_baseline_preserves_fields_and_order() {
        let pool = memory_pool().await;
        let group_id = "group's fixture";
        let ts = DateTime::from_timestamp(1_700_000_000, 123_456_789).unwrap();
        insert_group(&pool, &ClipboardGroup {
            id: group_id.into(),
            name: "Fixture".into(),
            icon: "fixture".into(),
            is_hidden: false,
            sort_order: 0,
            created_at: ts,
            updated_at: ts,
        }).await.unwrap();
        let id = "item's fixture";
        let mut item = sample_item(id);
        item.created_at = ts;
        item.updated_at = ts;
        item.note = Some("synthetic note".into());
        item.summary = Some("synthetic summary".into());
        item.search_text = Some("synthetic search".into());
        item.use_count = 9;
        item.is_sensitive = true;
        insert_item(&pool, &item).await.unwrap();
        let mut newer = sample_item("newer");
        newer.updated_at = DateTime::from_timestamp(1_700_000_001, 0).unwrap();
        newer.created_at = newer.updated_at;
        insert_item(&pool, &newer).await.unwrap();

        let snapshot = |item: ClipboardItem| serde_json::to_value(item).unwrap();
        let before = snapshot(find_item_by_id(&pool, id).await.unwrap().unwrap());
        let unrelated = snapshot(find_item_by_id(&pool, "newer").await.unwrap().unwrap());
        let mut expected = before.clone();

        assert!(toggle_item_favorite(&pool, id).await.unwrap());
        expected["isFavorite"] = true.into();
        assert_eq!(snapshot(find_item_by_id(&pool, id).await.unwrap().unwrap()), expected);
        mark_item_favorite(&pool, id).await.unwrap();
        mark_item_favorite(&pool, id).await.unwrap();
        assert_eq!(snapshot(find_item_by_id(&pool, id).await.unwrap().unwrap()), expected);
        assert!(!toggle_item_favorite(&pool, id).await.unwrap());
        assert_eq!(snapshot(find_item_by_id(&pool, id).await.unwrap().unwrap()), before);
        mark_item_favorite(&pool, id).await.unwrap();

        assert!(toggle_item_pinned(&pool, id).await.unwrap());
        expected["isPinned"] = true.into();
        assert_eq!(ids(&query_items(&pool, &ClipboardItemQuery::default()).await.unwrap()), [id, "newer"]);
        update_item_group(&pool, id, Some(group_id)).await.unwrap();
        expected["groupId"] = group_id.into();
        update_item_group(&pool, id, Some(group_id)).await.unwrap();
        assert_eq!(snapshot(find_item_by_id(&pool, id).await.unwrap().unwrap()), expected);

        let error = update_item_group(&pool, id, Some("missing group")).await.unwrap_err();
        assert_eq!(error.to_string(), "failed to update clipboard item group");
        assert!(matches!(metadata_sqlx_error(&error),
            Some(sqlx::Error::Database(error)) if error.is_foreign_key_violation()));
        assert_eq!(snapshot(find_item_by_id(&pool, id).await.unwrap().unwrap()), expected);
        update_item_group(&pool, id, None).await.unwrap();
        expected["groupId"] = serde_json::Value::Null;
        assert!(!toggle_item_pinned(&pool, id).await.unwrap());
        expected["isPinned"] = false.into();
        assert_eq!(snapshot(find_item_by_id(&pool, id).await.unwrap().unwrap()), expected);
        assert_eq!(snapshot(find_item_by_id(&pool, "newer").await.unwrap().unwrap()), unrelated);
        assert_eq!(ids(&query_items(&pool, &ClipboardItemQuery::default()).await.unwrap()), ["newer", id]);
    }

    #[tokio::test]
    async fn history_metadata_baseline_preserves_missing_and_closed_pool_semantics() {
        let pool = memory_pool().await;
        let missing = "missing's fixture";
        let error = toggle_item_favorite(&pool, missing).await.unwrap_err();
        assert_eq!(error.to_string(), "failed to toggle clipboard item favorite");
        assert!(matches!(metadata_sqlx_error(&error), Some(sqlx::Error::RowNotFound)));
        let error = toggle_item_pinned(&pool, missing).await.unwrap_err();
        assert_eq!(error.to_string(), "failed to toggle clipboard item pinned");
        assert!(matches!(metadata_sqlx_error(&error), Some(sqlx::Error::RowNotFound)));
        mark_item_favorite(&pool, missing).await.unwrap();
        update_item_group(&pool, missing, Some("missing group")).await.unwrap();
        update_item_group(&pool, missing, None).await.unwrap();
        assert!(find_item_by_id(&pool, missing).await.unwrap().is_none());
        pool.close().await;
        for (error, context) in [
            (toggle_item_favorite(&pool, missing).await.unwrap_err(), "failed to toggle clipboard item favorite"),
            (mark_item_favorite(&pool, missing).await.unwrap_err(), "failed to mark clipboard item favorite"),
            (toggle_item_pinned(&pool, missing).await.unwrap_err(), "failed to toggle clipboard item pinned"),
            (update_item_group(&pool, missing, None).await.unwrap_err(), "failed to update clipboard item group"),
        ] {
            assert_eq!(error.to_string(), context);
            assert!(matches!(metadata_sqlx_error(&error), Some(sqlx::Error::PoolClosed)));
        }
    }

    #[tokio::test]
    async fn shared_history_metadata_executes_on_the_existing_caller_pool() {
        let pool = memory_pool().await;
        let id = "shared's fixture";
        let item = sample_item(id);
        insert_item(&pool, &item).await.unwrap();

        assert!(history_metadata::toggle_item_favorite(&pool, id).await.unwrap());
        assert!(find_item_by_id(&pool, id).await.unwrap().unwrap().is_favorite);
        assert!(!toggle_item_favorite(&pool, id).await.unwrap());
        history_metadata::mark_item_favorite(&pool, id).await.unwrap();
        assert!(history_metadata::toggle_item_pinned(&pool, id).await.unwrap());
        let error = history_metadata::update_item_group(&pool, id, Some("missing group")).await.unwrap_err();
        assert!(matches!(error, sqlx::Error::Database(error) if error.is_foreign_key_violation()));
        history_metadata::update_item_group(&pool, id, None).await.unwrap();
        let found = find_item_by_id(&pool, id).await.unwrap().unwrap();
        assert!(found.is_favorite && found.is_pinned);
        assert_eq!(found.updated_at, item.updated_at);
        assert_eq!(found.content_hash, item.content_hash);
        assert_eq!(found.group_id, None);
        assert!(matches!(history_metadata::toggle_item_pinned(&pool, "missing").await,
            Err(sqlx::Error::RowNotFound)));
        history_metadata::mark_item_favorite(&pool, "missing").await.unwrap();
        history_metadata::update_item_group(&pool, "missing", Some("missing group")).await.unwrap();
        pool.close().await;
        assert!(matches!(history_metadata::toggle_item_favorite(&pool, id).await,
            Err(sqlx::Error::PoolClosed)));
    }

    #[tokio::test]
    async fn insert_and_find_by_id_roundtrip() {
        let pool = memory_pool().await;
        insert_item(&pool, &sample_item("a")).await.unwrap();

        let found = find_item_by_id(&pool, "a")
            .await
            .unwrap()
            .expect("item should exist");
        assert_eq!(found.id, "a");
        assert_eq!(found.content, "content-a");
        assert_eq!(found.kind, ClipboardKind::Text);
        assert_eq!(found.use_count, 1);

        assert!(find_item_by_id(&pool, "missing").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn upsert_inserts_when_content_is_new() {
        let pool = memory_pool().await;
        let result = upsert_item(&pool, &sample_item("a")).await.unwrap();
        assert_eq!(
            result,
            UpsertResult {
                id: "a".to_owned(),
                deduplicated: false,
            }
        );
        assert_eq!(
            find_item_by_id(&pool, "a")
                .await
                .unwrap()
                .unwrap()
                .use_count,
            1
        );
    }

    #[tokio::test]
    async fn upsert_dedups_same_content_bumping_use_count() {
        let pool = memory_pool().await;
        let first = sample_item("first");
        upsert_item(&pool, &first).await.unwrap();

        // 不同 id，但内容相同 → content_hash 相同 → 命中去重，不插入新行。
        let mut dup = sample_item("second");
        dup.content = first.content.clone();
        dup.content_hash = first.content_hash.clone();
        let result = upsert_item(&pool, &dup).await.unwrap();

        assert_eq!(
            result,
            UpsertResult {
                id: "first".to_owned(),
                deduplicated: true,
            }
        );
        // 仍只有一行，且命中行 use_count 累加到 2。
        let all = query_items(&pool, &ClipboardItemQuery::default())
            .await
            .unwrap();
        assert_eq!(ids(&all), ["first"]);
        assert_eq!(all[0].use_count, 2);
        assert!(find_item_by_id(&pool, "second").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn concurrent_upserts_and_conditional_import_share_one_hash() {
        use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
        use std::time::Duration;
        let temp = tempfile::tempdir().unwrap();
        let pool = SqlitePoolOptions::new()
            .max_connections(4)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(temp.path().join("history.db"))
                    .create_if_missing(true)
                    .foreign_keys(true)
                    .journal_mode(SqliteJournalMode::Wal)
                    .busy_timeout(Duration::from_secs(5)),
            )
            .await.unwrap();
        sqlx::migrate!("./migrations").run(&pool).await.unwrap();
        let first = sample_item("first");
        let mut capture_tasks = Vec::new();
        let start = std::sync::Arc::new(tokio::sync::Barrier::new(9));
        for i in 0..8 {
            let pool = pool.clone();
            let start = start.clone();
            let mut capture = first.clone();
            capture.id = format!("capture-{i}");
            capture_tasks.push(tokio::spawn(async move {
                start.wait().await;
                upsert_item(&pool, &capture).await.unwrap()
            }));
        }
        start.wait().await;
        // Same append-only dedup predicate as cloud import.
        let imported = sqlx::query(
            "INSERT INTO clipboard_items(id,kind,content,content_hash,platform,created_at,updated_at)
            SELECT ?, 'text', ?, ?, 'windows', ?, ?
            WHERE NOT EXISTS (SELECT 1 FROM clipboard_items WHERE content_hash = ?)",
        )
        .bind("imported").bind(&first.content).bind(&first.content_hash)
        .bind(first.created_at).bind(first.updated_at).bind(&first.content_hash)
        .execute(&pool).await.unwrap().rows_affected();
        let mut captured_new = 0;
        let mut ids = Vec::new();
        for task in capture_tasks {
            let result = task.await.unwrap();
            if !result.deduplicated { captured_new += 1; }
            ids.push(result.id);
        }
        let items = query_items(&pool, &ClipboardItemQuery::default()).await.unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(captured_new + imported, 1);
        assert!(ids.iter().all(|id| id == &items[0].id));
        assert_eq!(items[0].use_count, 8 + imported as i64);
        assert_eq!(items[0].created_at, first.created_at);
        pool.close().await;
    }

    #[tokio::test]
    async fn upsert_preserves_historical_duplicates_and_bumps_newest_created() {
        let pool = memory_pool().await;
        let older = sample_item("older");
        let mut newer = older.clone();
        newer.id = "newer".into();
        newer.created_at += chrono::Duration::seconds(1);
        newer.updated_at = newer.created_at;
        insert_item(&pool, &older).await.unwrap();
        insert_item(&pool, &newer).await.unwrap();
        let mut duplicate = older.clone();
        duplicate.id = "third".into();
        let result = upsert_item(&pool, &duplicate).await.unwrap();
        assert_eq!(result.id, "newer");
        assert!(result.deduplicated);
        assert_eq!(find_item_by_id(&pool, "older").await.unwrap().unwrap().use_count, 1);
        let updated = find_item_by_id(&pool, "newer").await.unwrap().unwrap();
        assert_eq!(updated.use_count, 2);
        assert_eq!(updated.created_at, newer.created_at);
        assert!(updated.updated_at > newer.updated_at);
        assert!(find_item_by_id(&pool, "third").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn upsert_keeps_distinct_content_separate() {
        let pool = memory_pool().await;
        upsert_item(&pool, &sample_item("a")).await.unwrap();
        upsert_item(&pool, &sample_item("b")).await.unwrap();

        let all = query_items(&pool, &ClipboardItemQuery::default())
            .await
            .unwrap();
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn query_default_sorts_by_updated_at() {
        assert_eq!(
            ClipboardItemQuery::default().sort,
            ClipboardItemSort::UpdatedAt
        );
    }

    #[test]
    fn content_hash_is_stable_and_kind_scoped() {
        // 同 kind 同内容 → 同哈希（稳定、可去重）。
        assert_eq!(
            content_hash(ClipboardKind::Text, "hello"),
            content_hash(ClipboardKind::Text, "hello")
        );
        // 内容不同 → 哈希不同。
        assert_ne!(
            content_hash(ClipboardKind::Text, "hello"),
            content_hash(ClipboardKind::Text, "world")
        );
        // 内容相同但 kind 不同 → 哈希不同（kind 前缀隔离）。
        assert_ne!(
            content_hash(ClipboardKind::Text, "same"),
            content_hash(ClipboardKind::Files, "same")
        );
    }

    #[tokio::test]
    async fn query_filters_by_kind() {
        let pool = memory_pool().await;
        let mut text = sample_item("text");
        text.kind = ClipboardKind::Text;
        let mut image = sample_item("image");
        image.kind = ClipboardKind::Image;
        insert_item(&pool, &text).await.unwrap();
        insert_item(&pool, &image).await.unwrap();

        let q = ClipboardItemQuery {
            kind: Some(ClipboardKind::Image),
            ..Default::default()
        };
        assert_eq!(ids(&query_items(&pool, &q).await.unwrap()), ["image"]);
    }

    #[tokio::test]
    async fn query_filters_by_favorite_and_pinned() {
        let pool = memory_pool().await;
        let plain = sample_item("plain");
        let mut fav = sample_item("fav");
        fav.is_favorite = true;
        let mut pin = sample_item("pin");
        pin.is_pinned = true;
        for item in [&plain, &fav, &pin] {
            insert_item(&pool, item).await.unwrap();
        }

        let favs = query_items(
            &pool,
            &ClipboardItemQuery {
                favorite: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(ids(&favs), ["fav"]);

        let pins = query_items(
            &pool,
            &ClipboardItemQuery {
                pinned: Some(true),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(ids(&pins), ["pin"]);
    }

    #[tokio::test]
    async fn query_filters_by_group() {
        let pool = memory_pool().await;
        let group = ClipboardGroup {
            id: "g1".to_owned(),
            name: "G1".to_owned(),
            icon: "i-lets-icons:folder".to_owned(),
            is_hidden: false,
            sort_order: 0,
            created_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
            updated_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
        };
        insert_group(&pool, &group).await.unwrap();

        let mut grouped = sample_item("grouped");
        grouped.group_id = Some("g1".to_owned());
        insert_item(&pool, &grouped).await.unwrap();
        insert_item(&pool, &sample_item("ungrouped")).await.unwrap();

        let q = ClipboardItemQuery {
            group_id: Some("g1".to_owned()),
            ..Default::default()
        };
        assert_eq!(ids(&query_items(&pool, &q).await.unwrap()), ["grouped"]);
    }

    #[tokio::test]
    async fn update_item_group_does_not_refresh_updated_at() {
        let pool = memory_pool().await;
        let group = ClipboardGroup {
            id: "g1".to_owned(),
            name: "G1".to_owned(),
            icon: "i-lets-icons:folder".to_owned(),
            is_hidden: false,
            sort_order: 0,
            created_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
            updated_at: DateTime::from_timestamp(1_700_000_000, 0).unwrap(),
        };
        insert_group(&pool, &group).await.unwrap();

        let item = sample_item("item");
        let original_updated_at = item.updated_at;
        insert_item(&pool, &item).await.unwrap();

        update_item_group(&pool, "item", Some("g1")).await.unwrap();

        let moved = find_item_by_id(&pool, "item").await.unwrap().unwrap();
        assert_eq!(moved.group_id, Some("g1".to_owned()));
        assert_eq!(moved.updated_at, original_updated_at);
    }

    #[tokio::test]
    async fn query_orders_pinned_first_then_by_sort() {
        let pool = memory_pool().await;
        let mut a = sample_item("a");
        a.created_at = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        a.updated_at = DateTime::from_timestamp(1_700_000_010, 0).unwrap();
        a.use_count = 9;
        let mut b = sample_item("b");
        b.created_at = DateTime::from_timestamp(1_700_000_010, 0).unwrap();
        b.updated_at = DateTime::from_timestamp(1_700_000_020, 0).unwrap();
        b.is_pinned = true;
        b.use_count = 1;
        let mut c = sample_item("c");
        c.created_at = DateTime::from_timestamp(1_700_000_020, 0).unwrap();
        c.updated_at = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
        c.use_count = 5;
        for item in [&a, &b, &c] {
            insert_item(&pool, item).await.unwrap();
        }

        // 置顶项 b 恒前置；其余按时间倒序 c(20) > a(0)。
        let by_time = query_items(
            &pool,
            &ClipboardItemQuery {
                sort: ClipboardItemSort::CreatedAt,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(ids(&by_time), ["b", "c", "a"]);

        // 置顶项 b 恒前置；其余按更新时间倒序 a(10) > c(0)。
        let by_updated = query_items(
            &pool,
            &ClipboardItemQuery {
                sort: ClipboardItemSort::UpdatedAt,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(ids(&by_updated), ["b", "a", "c"]);

        // 置顶项 b 恒前置；其余按使用次数倒序 a(9) > c(5)。
        let by_use = query_items(
            &pool,
            &ClipboardItemQuery {
                sort: ClipboardItemSort::UseCount,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(ids(&by_use), ["b", "a", "c"]);
    }

    #[tokio::test]
    async fn query_paginates_with_limit_and_offset() {
        let pool = memory_pool().await;
        for n in 0..5i64 {
            let mut item = sample_item(&format!("id{n}"));
            item.created_at = DateTime::from_timestamp(1_700_000_000 + n, 0).unwrap();
            insert_item(&pool, &item).await.unwrap();
        }

        let page = |limit, offset| ClipboardItemQuery {
            limit,
            offset,
            ..Default::default()
        };
        // created_at 倒序：id4, id3, id2, id1, id0
        assert_eq!(
            ids(&query_items(&pool, &page(2, 0)).await.unwrap()),
            ["id4", "id3"]
        );
        assert_eq!(
            ids(&query_items(&pool, &page(2, 2)).await.unwrap()),
            ["id2", "id1"]
        );
        assert_eq!(
            ids(&query_items(&pool, &page(2, 4)).await.unwrap()),
            ["id0"]
        );
    }

    #[tokio::test]
    async fn image_ocr_index_is_searchable_but_not_in_bulk_payload() {
        let pool = memory_pool().await;
        let mut image = sample_item("ocr-fixture");
        image.kind = ClipboardKind::Image;
        image.content = "synthetic.png".into();
        image.content_hash = content_hash(ClipboardKind::Image, &image.content);
        image.search_text = None;
        insert_item(&pool, &image).await.unwrap();
        assert!(!save_image_ocr_text(&pool, &image.id, "wrong-hash", "Widget").await.unwrap());
        assert!(save_image_ocr_text(&pool, &image.id, &image.content_hash, "Widget	Qty
Box	2").await.unwrap());
        assert!(!save_image_ocr_text(&pool, &image.id, &image.content_hash, "replacement").await.unwrap());
        let matches = query_items(&pool, &ClipboardItemQuery { keyword: Some("Widget".into()), ..Default::default() }).await.unwrap();
        assert_eq!(ids(&matches), ["ocr-fixture"]);
        assert!(matches[0].search_text.is_none());
        let saved = find_item_by_id(&pool, &image.id).await.unwrap().unwrap();
        assert_eq!(saved.search_text.as_deref(), Some("Widget	Qty
Box	2"));
        assert_eq!(saved.updated_at, image.updated_at);

        assert!(!replace_image_ocr_text(&pool, &image.id, &image.content_hash, Some("wrong"), Some("Retry")).await.unwrap());
        assert!(replace_image_ocr_text(&pool, &image.id, &image.content_hash, saved.search_text.as_deref(), Some("Retry result")).await.unwrap());
        let refreshed = find_item_by_id(&pool, &image.id).await.unwrap().unwrap();
        assert_eq!(refreshed.search_text.as_deref(), Some("Retry result"));
        assert_eq!(refreshed.updated_at, image.updated_at);
        let matches = query_items(&pool, &ClipboardItemQuery { keyword: Some("Retry".into()), ..Default::default() }).await.unwrap();
        assert_eq!(ids(&matches), ["ocr-fixture"]);
        assert!(replace_image_ocr_text(&pool, &image.id, &image.content_hash, Some("Retry result"), saved.search_text.as_deref()).await.unwrap());
        let mut sensitive = sample_item("sensitive-image");
        sensitive.kind = ClipboardKind::Image;
        sensitive.is_sensitive = true;
        sensitive.search_text = None;
        insert_item(&pool, &sensitive).await.unwrap();
        assert!(!save_image_ocr_text(&pool, &sensitive.id, &sensitive.content_hash, "Synthetic").await.unwrap());
    }
    #[tokio::test]
    async fn search_fts_matches_prefix_across_columns() {
        let pool = memory_pool().await;
        let mut a = sample_item("a");
        a.content = "hello rustacean".to_owned();
        a.search_text = Some("hello rustacean".to_owned());
        let mut b = sample_item("b");
        b.content = "goodbye world".to_owned();
        b.search_text = Some("searchable token".to_owned());
        let mut c = sample_item("c");
        c.content = "plain".to_owned();
        c.note = Some("annotated".to_owned());
        for item in [&a, &b, &c] {
            insert_item(&pool, item).await.unwrap();
        }

        let search = |kw: &str| ClipboardItemQuery {
            keyword: Some(kw.to_owned()),
            ..Default::default()
        };
        assert_eq!(
            ids(&query_items(&pool, &search("rust")).await.unwrap()),
            ["a"]
        );
        assert_eq!(
            ids(&query_items(&pool, &search("token")).await.unwrap()),
            ["b"]
        );
        assert_eq!(
            ids(&query_items(&pool, &search("annot")).await.unwrap()),
            ["c"]
        );
        assert!(query_items(&pool, &search("zzz")).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn search_fts_still_applies_filters() {
        let pool = memory_pool().await;
        let mut x = sample_item("x");
        x.content = "shared text".to_owned();
        x.search_text = Some("shared text".to_owned());
        x.is_favorite = true;
        let mut y = sample_item("y");
        y.content = "shared note".to_owned();
        y.search_text = Some("shared note".to_owned());
        insert_item(&pool, &x).await.unwrap();
        insert_item(&pool, &y).await.unwrap();

        let q = ClipboardItemQuery {
            keyword: Some("shared".to_owned()),
            favorite: Some(true),
            ..Default::default()
        };
        assert_eq!(ids(&query_items(&pool, &q).await.unwrap()), ["x"]);
    }

    #[tokio::test]
    async fn toggle_favorite_and_pinned_flip_flags() {
        let pool = memory_pool().await;
        insert_item(&pool, &sample_item("a")).await.unwrap();

        toggle_item_favorite(&pool, "a").await.unwrap();
        assert!(
            find_item_by_id(&pool, "a")
                .await
                .unwrap()
                .unwrap()
                .is_favorite
        );
        toggle_item_favorite(&pool, "a").await.unwrap();
        assert!(
            !find_item_by_id(&pool, "a")
                .await
                .unwrap()
                .unwrap()
                .is_favorite
        );

        toggle_item_pinned(&pool, "a").await.unwrap();
        assert!(
            find_item_by_id(&pool, "a")
                .await
                .unwrap()
                .unwrap()
                .is_pinned
        );
        toggle_item_pinned(&pool, "a").await.unwrap();
        assert!(
            !find_item_by_id(&pool, "a")
                .await
                .unwrap()
                .unwrap()
                .is_pinned
        );
    }

    #[tokio::test]
    async fn update_note_sets_and_clears() {
        let pool = memory_pool().await;
        insert_item(&pool, &sample_item("a")).await.unwrap();

        update_item_note(&pool, "a", Some("my note")).await.unwrap();
        assert_eq!(
            find_item_by_id(&pool, "a")
                .await
                .unwrap()
                .unwrap()
                .note
                .as_deref(),
            Some("my note")
        );

        update_item_note(&pool, "a", None).await.unwrap();
        assert_eq!(
            find_item_by_id(&pool, "a").await.unwrap().unwrap().note,
            None
        );
    }

    #[tokio::test]
    async fn increment_use_count_bumps_count_and_updated_at() {
        let pool = memory_pool().await;
        let item = sample_item("a");
        let original_updated_at = item.updated_at;
        insert_item(&pool, &item).await.unwrap();

        increment_item_use_count(&pool, "a").await.unwrap();

        let after = find_item_by_id(&pool, "a").await.unwrap().unwrap();
        assert_eq!(after.use_count, 2);
        assert!(after.updated_at > original_updated_at);
    }

    #[tokio::test]
    async fn delete_item_removes_row() {
        let pool = memory_pool().await;
        insert_item(&pool, &sample_item("a")).await.unwrap();

        // 文本行删除：无图片文件名返回。
        assert_eq!(delete_item(&pool, "a").await.unwrap(), None);
        assert!(find_item_by_id(&pool, "a").await.unwrap().is_none());

        // 记录不存在：同样返回 None，不报错。
        assert_eq!(delete_item(&pool, "missing").await.unwrap(), None);
    }

    #[tokio::test]
    async fn delete_image_item_returns_file_name() {
        let pool = memory_pool().await;
        let mut img = sample_item("img");
        img.kind = ClipboardKind::Image;
        img.content = "deadbeef.png".to_owned();
        img.content_hash = content_hash(ClipboardKind::Image, "deadbeef.png");
        insert_item(&pool, &img).await.unwrap();

        // 图片行删除：返回落盘文件名供调用方删图。
        assert_eq!(
            delete_item(&pool, "img").await.unwrap().as_deref(),
            Some("deadbeef.png")
        );
        assert!(find_item_by_id(&pool, "img").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn delete_items_returns_count_and_ignores_empty() {
        let pool = memory_pool().await;
        for id in ["a", "b", "c"] {
            insert_item(&pool, &sample_item(id)).await.unwrap();
        }

        assert_eq!(delete_items(&pool, &[]).await.unwrap(), 0);

        let removed = delete_items(
            &pool,
            &["a".to_owned(), "b".to_owned(), "missing".to_owned()],
        )
        .await
        .unwrap();
        assert_eq!(removed, 2);
        assert_eq!(
            ids(&query_items(&pool, &ClipboardItemQuery::default())
                .await
                .unwrap()),
            ["c"]
        );
    }

    #[tokio::test]
    async fn clear_items_optionally_keeps_favorites_and_pinned() {
        let pool = memory_pool().await;
        let mut fav = sample_item("fav");
        fav.is_favorite = true;
        fav.created_at = DateTime::from_timestamp(1_700_000_001, 0).unwrap();
        insert_item(&pool, &fav).await.unwrap();
        let mut pin = sample_item("pin");
        pin.is_pinned = true;
        pin.created_at = DateTime::from_timestamp(1_700_000_002, 0).unwrap();
        insert_item(&pool, &pin).await.unwrap();
        let mut both = sample_item("both");
        both.is_favorite = true;
        both.is_pinned = true;
        both.created_at = DateTime::from_timestamp(1_700_000_003, 0).unwrap();
        insert_item(&pool, &both).await.unwrap();
        let mut plain = sample_item("plain");
        plain.created_at = DateTime::from_timestamp(1_700_000_004, 0).unwrap();
        insert_item(&pool, &plain).await.unwrap();

        assert_eq!(clear_items(&pool, false, false).await.unwrap().removed, 1);
        assert_eq!(
            ids(&query_items(&pool, &ClipboardItemQuery::default())
                .await
                .unwrap()),
            ["both", "pin", "fav"]
        );

        assert_eq!(clear_items(&pool, true, false).await.unwrap().removed, 1);
        assert_eq!(
            ids(&query_items(&pool, &ClipboardItemQuery::default())
                .await
                .unwrap()),
            ["both", "pin"]
        );

        assert_eq!(clear_items(&pool, true, true).await.unwrap().removed, 2);
        assert!(query_items(&pool, &ClipboardItemQuery::default())
            .await
            .unwrap()
            .is_empty());
    }

    #[tokio::test]
    async fn cleanup_history_drops_old_items_keeping_pinned_and_favorite() {
        let pool = memory_pool().await;
        let mk = |id: &str, ts: i64, fav: bool, pin: bool| {
            let mut it = sample_item(id);
            it.created_at = DateTime::from_timestamp(ts, 0).unwrap();
            it.is_favorite = fav;
            it.is_pinned = pin;
            it
        };
        let old_plain = mk("old", 1_000, false, false);
        let old_fav = mk("old-fav", 1_000, true, false);
        let old_pin = mk("old-pin", 1_000, false, true);
        let recent = mk("recent", 9_000, false, false);
        for item in [&old_plain, &old_fav, &old_pin, &recent] {
            insert_item(&pool, item).await.unwrap();
        }

        let cutoff = DateTime::from_timestamp(5_000, 0).unwrap();
        let outcome = cleanup_history(&pool, Some(cutoff), None).await.unwrap();
        assert_eq!(outcome.removed, 1);
        assert!(outcome.image_files.is_empty());

        let all = query_items(&pool, &ClipboardItemQuery::default())
            .await
            .unwrap();
        // 置顶项恒前置；保留集合：old-pin、old-fav、recent。
        assert_eq!(ids(&all), ["old-pin", "recent", "old-fav"]);
    }

    #[tokio::test]
    async fn cleanup_history_enforces_max_count_keeping_pinned_and_favorite() {
        let pool = memory_pool().await;
        // 五条普通项 + 一条收藏 + 一条置顶；max_count = 2 时仅保留两条最新的普通项。
        for n in 0..5i64 {
            let mut it = sample_item(&format!("p{n}"));
            it.created_at = DateTime::from_timestamp(1_000 + n, 0).unwrap();
            insert_item(&pool, &it).await.unwrap();
        }
        let mut fav = sample_item("fav");
        fav.is_favorite = true;
        fav.created_at = DateTime::from_timestamp(500, 0).unwrap();
        insert_item(&pool, &fav).await.unwrap();
        let mut pin = sample_item("pin");
        pin.is_pinned = true;
        pin.created_at = DateTime::from_timestamp(400, 0).unwrap();
        insert_item(&pool, &pin).await.unwrap();

        let outcome = cleanup_history(&pool, None, Some(2)).await.unwrap();
        assert_eq!(outcome.removed, 3); // p0, p1, p2 被删
        assert!(outcome.image_files.is_empty());

        let all = query_items(&pool, &ClipboardItemQuery::default())
            .await
            .unwrap();
        assert_eq!(ids(&all), ["pin", "p4", "p3", "fav"]);
    }

    #[tokio::test]
    async fn cleanup_history_no_op_when_both_disabled() {
        let pool = memory_pool().await;
        insert_item(&pool, &sample_item("a")).await.unwrap();
        assert_eq!(cleanup_history(&pool, None, None).await.unwrap().removed, 0);
        assert_eq!(
            cleanup_history(&pool, None, Some(0)).await.unwrap().removed,
            0
        );
        let all = query_items(&pool, &ClipboardItemQuery::default())
            .await
            .unwrap();
        assert_eq!(ids(&all), ["a"]);
    }

    #[tokio::test]
    async fn cleanup_history_collects_deleted_image_file_names() {
        let pool = memory_pool().await;
        // 一条旧图片 + 一条旧文本，都早于 cutoff；只有图片应进入 image_files。
        let mut img = sample_item("img");
        img.kind = ClipboardKind::Image;
        img.content = "cafe1234.png".to_owned();
        img.content_hash = content_hash(ClipboardKind::Image, "cafe1234.png");
        img.created_at = DateTime::from_timestamp(1_000, 0).unwrap();
        let mut txt = sample_item("txt");
        txt.created_at = DateTime::from_timestamp(1_000, 0).unwrap();
        insert_item(&pool, &img).await.unwrap();
        insert_item(&pool, &txt).await.unwrap();

        let cutoff = DateTime::from_timestamp(5_000, 0).unwrap();
        let outcome = cleanup_history(&pool, Some(cutoff), None).await.unwrap();
        assert_eq!(outcome.removed, 2);
        assert_eq!(outcome.image_files, vec!["cafe1234.png".to_owned()]);
    }

    #[tokio::test]
    async fn history_execution_baseline_preserves_projected_values_and_defaults() {
        use crate::db::apps::upsert_app;
        use crate::db::models::{ClipboardApp, ClipboardSubKind};

        let pool = memory_pool().await;
        let created_at = DateTime::from_timestamp(1_700_000_100, 123_456_789).unwrap();
        let updated_at = DateTime::from_timestamp(1_700_000_200, 987_654_321).unwrap();
        insert_group(&pool, &ClipboardGroup {
            id: "projection-group".into(),
            name: "Synthetic group".into(),
            icon: "fixture".into(),
            is_hidden: false,
            sort_order: 0,
            created_at,
            updated_at,
        }).await.unwrap();
        upsert_app(&pool, &ClipboardApp {
            id: "projection-app".into(),
            name: "Synthetic source".into(),
            icon_file: Some("fixture-icon.png".into()),
            platform: Platform::Windows,
            created_at,
            updated_at,
        }).await.unwrap();

        // Populate every available projected column to catch omitted/swapped
        // fields in a future typed-row conversion. No path is ever opened.
        let mut rich = sample_item("projection'row");
        rich.kind = ClipboardKind::Files;
        rich.sub_kind = Some(ClipboardSubKind::Path);
        rich.group_id = Some("projection-group".into());
        rich.source_app_id = Some("projection-app".into());
        rich.content = "fixture-file-a\nfixture-file-b".into();
        rich.content_hash = content_hash(rich.kind, &rich.content);
        rich.search_text = Some("synthetic searchable".into());
        rich.summary = Some("synthetic summary".into());
        rich.file_types = Some("f,d".into());
        rich.size = Some(9_876_543);
        rich.width = Some(120);
        rich.height = Some(90);
        rich.use_count = 123;
        rich.is_favorite = true;
        rich.is_pinned = true;
        rich.is_sensitive = true;
        rich.platform = Platform::Windows;
        rich.note = Some("synthetic note".into());
        rich.created_at = created_at;
        rich.updated_at = updated_at;

        let nulls = sample_item("null-columns");
        insert_item(&pool, &rich).await.unwrap();
        insert_item(&pool, &nulls).await.unwrap();

        let (page, count) = query_items_page(&pool, &ClipboardItemQuery::default()).await.unwrap();
        assert_eq!(count, 2);
        assert_eq!(ids(&page), ["projection'row", "null-columns"]);

        let mut expected_rich = rich.clone();
        expected_rich.source_app_name = Some("Synthetic source".into());
        expected_rich.source_app_icon_file = Some("fixture-icon.png".into());
        let mut expected_nulls = nulls.clone();
        expected_nulls.content.clear(); // text list projection, not full history
        expected_nulls.search_text = None;
        for (projected, expected) in page.iter().zip([&expected_rich, &expected_nulls]) {
            assert_eq!(serde_json::to_value(projected).unwrap(), serde_json::to_value(expected).unwrap());
            assert_eq!(projected.created_at, expected.created_at);
            assert_eq!(projected.updated_at, expected.updated_at);
            assert!(projected.source_app_icon_path.is_none());
            assert!(projected.image_thumbnail_path.is_none());
            assert!(projected.file_entries.is_none());
            assert!(projected.files_preview_kind.is_none());
            assert!(projected.available_actions.is_empty());
            assert!(projected.color_preview.is_none());
            assert!(projected.display_created_at.is_empty());
            let by_id = find_item_for_list_by_id(&pool, &projected.id).await.unwrap().unwrap();
            assert_eq!(serde_json::to_value(by_id).unwrap(), serde_json::to_value(expected).unwrap());
        }
        assert!(find_item_for_list_by_id(&pool, "absent").await.unwrap().is_none());

        // Exercise the actual shared API directly with the same caller-owned
        // migrated pool, existing UTC codec, and a second owned text codec.
        let query = ClipboardItemQuery::default();
        let prepared = PreparedHistoryQuery::new(&query);
        let direct = fetch_history_list_page::<DateTime<Utc>>(&pool, &prepared).await.unwrap();
        assert_eq!(direct.len(), 2);
        assert_eq!(direct[0].created_at, created_at);
        assert_eq!(direct[0].updated_at, updated_at);
        assert!(direct[0].is_sensitive);
        for (raw, expected) in direct.into_iter().zip([&expected_rich, &expected_nulls]) {
            assert_eq!(
                serde_json::to_value(ClipboardItem::from(raw)).unwrap(),
                serde_json::to_value(expected).unwrap()
            );
        }
        assert_eq!(count_history_list(&pool, &prepared).await.unwrap(), 2);
        let direct = find_history_list_item::<DateTime<Utc>>(&pool, &rich.id).await.unwrap().unwrap();
        assert_eq!(serde_json::to_value(ClipboardItem::from(direct)).unwrap(), serde_json::to_value(&expected_rich).unwrap());
        assert!(find_history_list_item::<DateTime<Utc>>(&pool, "absent").await.unwrap().is_none());
        let stored: String = sqlx::query_scalar("SELECT created_at FROM clipboard_items WHERE id = ?")
            .bind(&rich.id).fetch_one(&pool).await.unwrap();
        let direct_text = find_history_list_item::<String>(&pool, &rich.id).await.unwrap().unwrap();
        assert_eq!(direct_text.created_at, stored);
        let full = find_item_by_id(&pool, &rich.id).await.unwrap().unwrap();
        assert_eq!(serde_json::to_value(full).unwrap(), serde_json::to_value(&rich).unwrap());
        let full = find_item_by_id(&pool, &nulls.id).await.unwrap().unwrap();
        assert_eq!(serde_json::to_value(full).unwrap(), serde_json::to_value(&nulls).unwrap());
    }

    #[tokio::test]
    async fn history_execution_baseline_preserves_host_error_contexts() {
        let pool = memory_pool().await;
        pool.close().await;
        let query = ClipboardItemQuery::default();
        let prepared = PreparedHistoryQuery::new(&query);
        assert_eq!(
            fetch_items(&pool, &prepared).await.unwrap_err().to_string(),
            "failed to query clipboard items"
        );
        assert_eq!(
            fetch_items_count(&pool, &prepared).await.unwrap_err().to_string(),
            "failed to count filtered clipboard items"
        );
        assert_eq!(
            find_item_for_list_by_id(&pool, "absent").await.unwrap_err().to_string(),
            "failed to find clipboard item (list view) by id"
        );

        // Shared execution propagates the original SQLx failure; the Tauri
        // wrappers alone provide the preserved public error context.
        assert!(matches!(
            fetch_history_list_page::<DateTime<Utc>>(&pool, &prepared).await,
            Err(sqlx::Error::PoolClosed)
        ));
        assert!(matches!(
            count_history_list(&pool, &prepared).await,
            Err(sqlx::Error::PoolClosed)
        ));
        assert!(matches!(
            find_history_list_item::<DateTime<Utc>>(&pool, "absent").await,
            Err(sqlx::Error::PoolClosed)
        ));
    }

    #[tokio::test]
    async fn history_read_query_contract_preserves_existing_rows_filters_and_projections() {
        use crate::db::apps::upsert_app;
        use crate::db::models::ClipboardApp;

        let pool = memory_pool().await;
        let stamp = |n: i64| DateTime::from_timestamp(1_700_000_000 + n, 0).unwrap();
        let group_id = "group's one";
        insert_group(&pool, &ClipboardGroup {
            id: group_id.into(),
            name: "Synthetic group".into(),
            icon: "fixture".into(),
            is_hidden: false,
            sort_order: 0,
            created_at: stamp(0),
            updated_at: stamp(0),
        }).await.unwrap();
        upsert_app(&pool, &ClipboardApp {
            id: "fixture-app".into(),
            name: "Synthetic app".into(),
            icon_file: Some("fixture.png".into()),
            platform: Platform::Windows,
            created_at: stamp(0),
            updated_at: stamp(0),
        }).await.unwrap();

        let mut pin = sample_item("pinned");
        pin.group_id = Some(group_id.into());
        pin.source_app_id = Some("fixture-app".into());
        pin.is_pinned = true;
        pin.is_favorite = true;
        pin.is_sensitive = true;
        pin.created_at = stamp(100);
        pin.updated_at = stamp(100);
        pin.search_text = Some("中文搜索 needle".into());
        pin.summary = Some("Synthetic sensitive summary".into());

        let mut newer = sample_item("newer");
        newer.group_id = Some(group_id.into());
        newer.created_at = stamp(500);
        newer.updated_at = stamp(300);
        newer.use_count = 9;
        newer.search_text = Some("中文搜索 needle literal%".into());
        let mut older = newer.clone();
        older.id = "older".into();
        older.created_at = stamp(200);
        older.is_favorite = true;
        older.search_text = Some("中文搜索 needle".into());
        older.note = Some(r"literal_ \\ marker".into());
        // Historical duplicate fingerprints are not a read-time dedup operation.
        assert_eq!(newer.content_hash, older.content_hash);

        let mut image = sample_item("image");
        image.kind = ClipboardKind::Image;
        image.content = "fixture.png".into();
        image.content_hash = content_hash(image.kind, &image.content);
        image.search_text = Some("needle image OCR".into());
        image.created_at = stamp(400);
        image.updated_at = stamp(400);
        image.is_favorite = true;
        image.use_count = 4;

        let mut files = sample_item("files");
        files.kind = ClipboardKind::Files;
        files.content = "synthetic-file.txt".into();
        files.content_hash = content_hash(files.kind, &files.content);
        files.search_text = Some("file ref".into());
        files.created_at = stamp(300);
        files.updated_at = stamp(200);
        files.use_count = 8;

        for item in [&pin, &newer, &older, &image, &files] {
            insert_item(&pool, item).await.unwrap();
        }

        let query = ClipboardItemQuery::default();
        let (all, total) = query_items_page(&pool, &query).await.unwrap();
        assert_eq!(total, 5);
        assert_eq!(ids(&all), ["pinned", "image", "newer", "older", "files"]);

        for (sort, expected) in [
            (ClipboardItemSort::CreatedAt, ["pinned", "newer", "image", "files", "older"]),
            (ClipboardItemSort::UseCount, ["pinned", "newer", "older", "files", "image"]),
        ] {
            let q = ClipboardItemQuery { sort, ..query.clone() };
            assert_eq!(ids(&query_items(&pool, &q).await.unwrap()), expected);
        }

        let q = ClipboardItemQuery {
            kind: Some(ClipboardKind::Image),
            favorite: Some(false),
            group: Some(ClipboardGroupFilter::Text),
            group_id: Some(group_id.into()),
            limit: 1,
            offset: 1,
            ..query.clone()
        };
        let (page, count) = query_items_page(&pool, &q).await.unwrap();
        assert_eq!(ids(&page), ["newer"]);
        assert_eq!(count, 3);
        let (empty, count) = query_items_page(&pool, &ClipboardItemQuery { offset: 99, ..q.clone() }).await.unwrap();
        assert!(empty.is_empty());
        assert_eq!(count, 3);
        let q = ClipboardItemQuery { group_id: Some("group's missing".into()), ..q };
        assert_eq!(query_items_page(&pool, &q).await.unwrap().1, 0);

        let favorite = ClipboardItemQuery {
            kind: Some(ClipboardKind::Files),
            favorite: Some(false),
            group: Some(ClipboardGroupFilter::Favorite),
            ..query.clone()
        };
        assert_eq!(ids(&query_items(&pool, &favorite).await.unwrap()), ["pinned", "image", "older"]);
        let all_tab = ClipboardItemQuery {
            group: Some(ClipboardGroupFilter::All),
            pinned: Some(false),
            ..favorite.clone()
        };
        assert_eq!(ids(&query_items(&pool, &all_tab).await.unwrap()), ["image", "newer", "older", "files"]);
        let explicit = ClipboardItemQuery {
            kind: Some(ClipboardKind::Text), favorite: Some(true), pinned: Some(false), ..query.clone()
        };
        assert_eq!(ids(&query_items(&pool, &explicit).await.unwrap()), ["older"]);

        for (term, expected) in [
            ("中文", vec!["pinned", "newer", "older"]),
            ("中文搜", vec!["pinned", "newer", "older"]),
            ("needle", vec!["pinned", "image", "newer", "older"]),
            ("%", vec!["newer"]),
            ("_", vec!["older"]),
            ("\\", vec!["older"]),
        ] {
            let q = ClipboardItemQuery { keyword: Some(term.into()), ..query.clone() };
            let (matches, count) = query_items_page(&pool, &q).await.unwrap();
            assert_eq!(ids(&matches), expected, "term={term:?}");
            assert_eq!(count, expected.len() as i64);
        }

        assert!(all[0].is_sensitive);
        assert!(all[0].content.is_empty());
        assert!(all[0].search_text.is_none());
        // Internal raw projection keeps summary/flag; existing command layer
        // remains responsible for redaction before exposing the list to UI.
        assert_eq!(all[0].summary, pin.summary);
        assert_eq!(all[0].source_app_name.as_deref(), Some("Synthetic app"));
        assert_eq!(all[0].source_app_icon_file.as_deref(), Some("fixture.png"));
        assert_eq!(all[1].content, image.content);
        assert!(all[1].search_text.is_none());
        assert_eq!(all[4].content, files.content);
        assert_eq!(all[4].search_text, files.search_text);
        for from_page in &all {
            let by_id = find_item_for_list_by_id(&pool, &from_page.id).await.unwrap().unwrap();
            assert_eq!(serde_json::to_value(from_page).unwrap(), serde_json::to_value(&by_id).unwrap());
        }
        assert!(find_item_for_list_by_id(&pool, "missing").await.unwrap().is_none());
        let duplicate = find_item_by_content_hash(&pool, &newer.content_hash).await.unwrap().unwrap();
        assert_eq!(duplicate.id, newer.id);
        // Every full original row remains intact after all read queries.
        for original in [&pin, &newer, &older, &image, &files] {
            let full = find_item_by_id(&pool, &original.id).await.unwrap().unwrap();
            assert_eq!(serde_json::to_value(original).unwrap(), serde_json::to_value(&full).unwrap());
        }
    }

}

#![cfg(feature = "sqlite-types")]

use chrono::{DateTime, Utc};
use paste3000_core::history_write::{
    content_hash, insert_item, upsert_item, upsert_item_with_groups, CaptureItem, UpsertResult,
};
use paste3000_core::{ClipboardKind, ClipboardSubKind, Platform};
use sqlx::sqlite::{SqliteConnectOptions, SqliteJournalMode, SqlitePoolOptions};
use sqlx::SqlitePool;
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration as StdDuration;

const MIGRATIONS: [&str; 3] = [
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../src-tauri/migrations/0001_init.sql"
    )),
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../src-tauri/migrations/0002_html_repair.sql"
    )),
    include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../src-tauri/migrations/0003_history_hot_path.sql"
    )),
];

const SELECT_ITEM_BY_ID: &str = "SELECT id, kind, sub_kind, group_id, source_app_id, content, \
    content_hash, search_text, summary, file_types, size, width, height, use_count, is_favorite, \
    is_pinned, is_sensitive, platform, note, created_at, updated_at FROM clipboard_items WHERE id = ?";

#[derive(Debug, sqlx::FromRow)]
struct StoredRow {
    id: String,
    kind: ClipboardKind,
    sub_kind: Option<ClipboardSubKind>,
    group_id: Option<String>,
    source_app_id: Option<String>,
    content: String,
    content_hash: String,
    search_text: Option<String>,
    summary: Option<String>,
    file_types: Option<String>,
    size: Option<i64>,
    width: Option<i64>,
    height: Option<i64>,
    use_count: i64,
    is_favorite: bool,
    is_pinned: bool,
    is_sensitive: bool,
    platform: Platform,
    note: Option<String>,
    created_at: DateTime<Utc>,
    updated_at: DateTime<Utc>,
}

async fn migrate(pool: &SqlitePool) {
    let mut conn = pool.acquire().await.unwrap();
    for sql in MIGRATIONS {
        sqlx::raw_sql(sql).execute(&mut *conn).await.unwrap();
    }
}

async fn memory_pool() -> SqlitePool {
    let options = SqliteConnectOptions::from_str("sqlite::memory:")
        .unwrap()
        .foreign_keys(true);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .unwrap();
    migrate(&pool).await;
    pool
}

async fn file_pool(path: &std::path::Path, max_connections: u32) -> SqlitePool {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .foreign_keys(true)
        .journal_mode(SqliteJournalMode::Wal)
        .busy_timeout(StdDuration::from_secs(10));
    SqlitePoolOptions::new()
        .max_connections(max_connections)
        .connect_with(options)
        .await
        .unwrap()
}

fn sample_item<'a>(id: &'a str, content: &'a str, hash: &'a str) -> CaptureItem<'a> {
    let ts = DateTime::from_timestamp(1_700_000_000, 0).unwrap();
    CaptureItem {
        id,
        kind: ClipboardKind::Text,
        sub_kind: None,
        group_id: None,
        source_app_id: None,
        content,
        content_hash: hash,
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
    }
}

async fn fetch_row(pool: &SqlitePool, id: &str) -> Option<StoredRow> {
    sqlx::query_as::<_, StoredRow>(SELECT_ITEM_BY_ID)
        .bind(id)
        .fetch_optional(pool)
        .await
        .unwrap()
}

async fn row_count(pool: &SqlitePool) -> i64 {
    sqlx::query_scalar("SELECT COUNT(*) FROM clipboard_items")
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn add_group(pool: &SqlitePool, id: &str) {
    sqlx::query(
        "INSERT INTO clipboard_groups(id, name, icon, created_at, updated_at) \
         VALUES (?, ?, 'icon', '2023-11-14T00:00:00Z', '2023-11-14T00:00:00Z')",
    )
    .bind(id)
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
}

async fn add_app(pool: &SqlitePool, id: &str) {
    sqlx::query(
        "INSERT INTO clipboard_apps(id, name, platform, created_at, updated_at) \
         VALUES (?, ?, 'windows', '2023-11-14T00:00:00Z', '2023-11-14T00:00:00Z')",
    )
    .bind(id)
    .bind(id)
    .execute(pool)
    .await
    .unwrap();
}

#[test]
fn content_hash_is_blake3_of_kind_prefixed_content() {
    let digest = blake3::hash(b"text:hello").to_hex().to_string();
    let text_hash: String = content_hash(ClipboardKind::Text, "hello");
    assert_eq!(text_hash, digest);
    assert_eq!(text_hash.len(), 64);
    assert_eq!(
        content_hash(ClipboardKind::Text, "hello"),
        content_hash(ClipboardKind::Text, "hello")
    );
    assert_ne!(
        content_hash(ClipboardKind::Text, "same"),
        content_hash(ClipboardKind::Files, "same")
    );
    assert_ne!(
        content_hash(ClipboardKind::Image, "same"),
        content_hash(ClipboardKind::Files, "same")
    );
}

#[tokio::test]
async fn upsert_inserts_preserving_all_21_columns_and_insert_item_never_dedups() {
    let pool = memory_pool().await;
    add_group(&pool, "g'1").await;
    add_app(&pool, "app'1").await;

    let content = "<p>quote ' utf8 中</p>";
    let hash = content_hash(ClipboardKind::Text, content);
    let rich = CaptureItem {
        id: "row'1",
        kind: ClipboardKind::Text,
        sub_kind: Some(ClipboardSubKind::Html),
        group_id: Some("g'1"),
        source_app_id: Some("app'1"),
        content,
        content_hash: &hash,
        search_text: Some("search ' text"),
        summary: Some("summary"),
        file_types: Some("f,d"),
        size: Some(4096),
        width: Some(800),
        height: Some(600),
        use_count: 4,
        is_favorite: true,
        is_pinned: true,
        is_sensitive: false,
        platform: Platform::Macos,
        note: Some("note '"),
        created_at: DateTime::from_timestamp(1_700_000_123, 123_456_789).unwrap(),
        updated_at: DateTime::from_timestamp(1_700_000_456, 987_654_321).unwrap(),
    };

    let result: UpsertResult = upsert_item(&pool, &rich).await.unwrap();
    assert_eq!(
        result,
        UpsertResult {
            id: "row'1".to_owned(),
            deduplicated: false,
        }
    );

    let row = fetch_row(&pool, rich.id).await.expect("inserted row");
    assert_eq!(row.id, rich.id);
    assert_eq!(row.kind, rich.kind);
    assert_eq!(row.sub_kind, rich.sub_kind);
    assert_eq!(row.group_id.as_deref(), rich.group_id);
    assert_eq!(row.source_app_id.as_deref(), rich.source_app_id);
    assert_eq!(row.content, rich.content);
    assert_eq!(row.content_hash, rich.content_hash);
    assert_eq!(row.search_text.as_deref(), rich.search_text);
    assert_eq!(row.summary.as_deref(), rich.summary);
    assert_eq!(row.file_types.as_deref(), rich.file_types);
    assert_eq!(row.size, rich.size);
    assert_eq!(row.width, rich.width);
    assert_eq!(row.height, rich.height);
    assert_eq!(row.use_count, rich.use_count);
    assert_eq!(row.is_favorite, rich.is_favorite);
    assert_eq!(row.is_pinned, rich.is_pinned);
    assert_eq!(row.is_sensitive, rich.is_sensitive);
    assert_eq!(row.platform, rich.platform);
    assert_eq!(row.note.as_deref(), rich.note);
    assert_eq!(row.created_at, rich.created_at);
    assert_eq!(row.updated_at, rich.updated_at);

    let plain_dup = CaptureItem {
        id: "row-no-dedup",
        ..rich
    };
    insert_item(&pool, &plain_dup).await.unwrap();
    assert_eq!(row_count(&pool).await, 2);

    let err = insert_item(&pool, &rich).await.unwrap_err();
    assert!(matches!(err, sqlx::Error::Database(e) if e.is_unique_violation()));
    assert_eq!(row_count(&pool).await, 2);
    pool.close().await;
}

#[tokio::test]
async fn upsert_item_inserts_distinct_and_dedups_repeated_content() {
    let pool = memory_pool().await;
    let hash_a = content_hash(ClipboardKind::Text, "alpha");
    let hash_b = content_hash(ClipboardKind::Text, "beta");

    let first = upsert_item(&pool, &sample_item("a", "alpha", &hash_a))
        .await
        .unwrap();
    assert_eq!(
        first,
        UpsertResult {
            id: "a".to_owned(),
            deduplicated: false
        }
    );

    let repeat = upsert_item(&pool, &sample_item("a2", "alpha", &hash_a))
        .await
        .unwrap();
    assert_eq!(
        repeat,
        UpsertResult {
            id: "a".to_owned(),
            deduplicated: true
        }
    );
    assert!(fetch_row(&pool, "a2").await.is_none());
    assert_eq!(fetch_row(&pool, "a").await.unwrap().use_count, 2);

    let distinct = upsert_item(&pool, &sample_item("b", "beta", &hash_b))
        .await
        .unwrap();
    assert!(!distinct.deduplicated);
    assert_eq!(row_count(&pool).await, 2);
    pool.close().await;
}

#[tokio::test]
async fn historical_duplicates_bump_only_newest_created_and_preserve_group() {
    let pool = memory_pool().await;
    add_group(&pool, "g-old").await;
    add_group(&pool, "g-manual").await;

    let content = "duplicated content";
    let hash = content_hash(ClipboardKind::Text, content);
    let older = CaptureItem {
        use_count: 3,
        group_id: Some("g-old"),
        ..sample_item("older", content, &hash)
    };
    let newer = CaptureItem {
        use_count: 4,
        group_id: Some("g-manual"),
        created_at: DateTime::from_timestamp(1_700_000_010, 0).unwrap(),
        updated_at: DateTime::from_timestamp(1_700_000_020, 0).unwrap(),
        ..sample_item("newer", content, &hash)
    };
    insert_item(&pool, &older).await.unwrap();
    insert_item(&pool, &newer).await.unwrap();

    let polls = Arc::new(AtomicUsize::new(0));
    let polls_in_iter = polls.clone();
    let candidates = std::iter::once("g-old").inspect(move |_| {
        polls_in_iter.fetch_add(1, Ordering::SeqCst);
    });
    let duplicate = CaptureItem {
        id: "third",
        ..sample_item("third", content, &hash)
    };
    let result = upsert_item_with_groups(&pool, &duplicate, candidates)
        .await
        .unwrap();

    assert_eq!(
        result,
        UpsertResult {
            id: "newer".to_owned(),
            deduplicated: true,
        }
    );
    assert_eq!(polls.load(Ordering::SeqCst), 0);
    assert_eq!(row_count(&pool).await, 2);
    assert!(fetch_row(&pool, "third").await.is_none());

    let older_after = fetch_row(&pool, "older").await.unwrap();
    assert_eq!(older_after.use_count, 3);
    assert_eq!(older_after.updated_at, older.updated_at);

    let newer_after = fetch_row(&pool, "newer").await.unwrap();
    assert_eq!(newer_after.use_count, 5);
    assert_eq!(newer_after.created_at, newer.created_at);
    assert!(newer_after.updated_at > newer.updated_at);
    assert_eq!(newer_after.group_id.as_deref(), Some("g-manual"));
    pool.close().await;
}

#[tokio::test]
async fn auto_group_picks_first_existing_group_and_respects_eligibility() {
    let pool = memory_pool().await;
    for id in ["g1", "g2", "manual"] {
        add_group(&pool, id).await;
    }

    let hash = content_hash(ClipboardKind::Text, "group me");
    let grouped = upsert_item_with_groups(
        &pool,
        &sample_item("g-item", "group me", &hash),
        ["missing", "g2", "g1"].into_iter(),
    )
    .await
    .unwrap();
    assert_eq!(
        grouped,
        UpsertResult {
            id: "g-item".to_owned(),
            deduplicated: false,
        }
    );
    assert_eq!(
        fetch_row(&pool, "g-item")
            .await
            .unwrap()
            .group_id
            .as_deref(),
        Some("g2")
    );

    let hash_missing = content_hash(ClipboardKind::Text, "only missing group");
    upsert_item_with_groups(
        &pool,
        &sample_item("m-item", "only missing group", &hash_missing),
        ["nope-1", "nope-2"].into_iter(),
    )
    .await
    .unwrap();
    assert_eq!(fetch_row(&pool, "m-item").await.unwrap().group_id, None);

    let sensitive_hash = content_hash(ClipboardKind::Text, "sensitive");
    let polls = Arc::new(AtomicUsize::new(0));
    let polls_in_iter = polls.clone();
    let sensitive = CaptureItem {
        is_sensitive: true,
        ..sample_item("s-item", "sensitive", &sensitive_hash)
    };
    upsert_item_with_groups(
        &pool,
        &sensitive,
        ["g1"].into_iter().inspect(move |_| {
            polls_in_iter.fetch_add(1, Ordering::SeqCst);
        }),
    )
    .await
    .unwrap();
    assert_eq!(polls.load(Ordering::SeqCst), 0);
    assert_eq!(fetch_row(&pool, "s-item").await.unwrap().group_id, None);

    let manual_hash = content_hash(ClipboardKind::Text, "already grouped");
    let polls = Arc::new(AtomicUsize::new(0));
    let polls_in_iter = polls.clone();
    let manual = CaptureItem {
        group_id: Some("manual"),
        ..sample_item("manual-item", "already grouped", &manual_hash)
    };
    upsert_item_with_groups(
        &pool,
        &manual,
        ["g1"].into_iter().inspect(move |_| {
            polls_in_iter.fetch_add(1, Ordering::SeqCst);
        }),
    )
    .await
    .unwrap();
    assert_eq!(polls.load(Ordering::SeqCst), 0);
    assert_eq!(
        fetch_row(&pool, "manual-item")
            .await
            .unwrap()
            .group_id
            .as_deref(),
        Some("manual")
    );

    let image_hash = content_hash(ClipboardKind::Image, "pic.png");
    let polls = Arc::new(AtomicUsize::new(0));
    let polls_in_iter = polls.clone();
    let image = CaptureItem {
        kind: ClipboardKind::Image,
        ..sample_item("img-item", "pic.png", &image_hash)
    };
    upsert_item_with_groups(
        &pool,
        &image,
        ["g1"].into_iter().inspect(move |_| {
            polls_in_iter.fetch_add(1, Ordering::SeqCst);
        }),
    )
    .await
    .unwrap();
    assert_eq!(polls.load(Ordering::SeqCst), 0);
    assert_eq!(fetch_row(&pool, "img-item").await.unwrap().group_id, None);
    pool.close().await;
}

#[tokio::test]
async fn grouped_insert_failure_falls_back_to_ungrouped_without_false_report() {
    let pool = memory_pool().await;
    add_group(&pool, "g1").await;
    add_group(&pool, "g2").await;
    sqlx::raw_sql(
        "CREATE TRIGGER reject_grouped_capture BEFORE INSERT ON clipboard_items \
         WHEN NEW.group_id IS NOT NULL BEGIN SELECT RAISE(ABORT, 'reject grouped'); END;",
    )
    .execute(&pool)
    .await
    .unwrap();

    let hash = content_hash(ClipboardKind::Text, "fallback text");
    let result = upsert_item_with_groups(
        &pool,
        &sample_item("fb", "fallback text", &hash),
        ["g1", "g2"].into_iter(),
    )
    .await
    .unwrap();

    assert_eq!(
        result,
        UpsertResult {
            id: "fb".to_owned(),
            deduplicated: false,
        }
    );
    let row = fetch_row(&pool, "fb").await.expect("fallback row inserted");
    assert_eq!(row.group_id, None, "failed grouped insert must not pick g2");
    assert_eq!(row_count(&pool).await, 1);

    sqlx::raw_sql(
        "DROP TRIGGER reject_grouped_capture;
         CREATE TRIGGER reject_all_capture BEFORE INSERT ON clipboard_items
         BEGIN SELECT RAISE(ABORT, 'reject all'); END;",
    )
    .execute(&pool)
    .await
    .unwrap();
    let hash = content_hash(ClipboardKind::Text, "fallback also fails");
    let err = upsert_item_with_groups(
        &pool,
        &sample_item("fb-err", "fallback also fails", &hash),
        ["g1", "g2"].into_iter(),
    )
    .await
    .unwrap_err();
    assert!(matches!(err, sqlx::Error::Database(_)));
    assert_eq!(row_count(&pool).await, 1);
    assert!(fetch_row(&pool, "fb-err").await.is_none());
    pool.close().await;
}

#[tokio::test]
async fn failed_inserts_return_errors_roll_back_and_never_report_success() {
    let pool = memory_pool().await;
    add_group(&pool, "g1").await;

    // CHECK failure rejects the ungrouped insert and returns Err without leaving a row.
    let blank_hash = content_hash(ClipboardKind::Files, "   ");
    let blank = CaptureItem {
        kind: ClipboardKind::Files,
        ..sample_item("bad-files", "   ", &blank_hash)
    };
    let err = upsert_item_with_groups(&pool, &blank, ["g1"].into_iter())
        .await
        .unwrap_err();
    assert!(matches!(err, sqlx::Error::Database(e) if e.is_check_violation()));
    assert_eq!(row_count(&pool).await, 0);

    // Foreign-key failure must also leave no row and release the writer lock.
    let fk_hash = content_hash(ClipboardKind::Text, "fk test");
    let bad_fk = CaptureItem {
        source_app_id: Some("missing-app"),
        ..sample_item("bad-fk", "fk test", &fk_hash)
    };
    let err = upsert_item(&pool, &bad_fk).await.unwrap_err();
    assert!(matches!(err, sqlx::Error::Database(e) if e.is_foreign_key_violation()));
    assert_eq!(row_count(&pool).await, 0);

    // Pool remains usable after rollback; BEGIN IMMEDIATE lock is not leaked.
    let ok_hash = content_hash(ClipboardKind::Text, "after failure");
    let ok = upsert_item(
        &pool,
        &sample_item("after-failure", "after failure", &ok_hash),
    )
    .await
    .unwrap();
    assert_eq!(
        ok,
        UpsertResult {
            id: "after-failure".to_owned(),
            deduplicated: false,
        }
    );

    // Same primary key with a different hash must fail without bumping the existing row.
    let existing = fetch_row(&pool, "after-failure").await.unwrap();
    let other_hash = content_hash(ClipboardKind::Text, "different payload");
    let conflict = CaptureItem {
        content: "different payload",
        content_hash: &other_hash,
        ..sample_item("after-failure", "different payload", &other_hash)
    };
    let err = upsert_item(&pool, &conflict).await.unwrap_err();
    assert!(matches!(err, sqlx::Error::Database(e) if e.is_unique_violation()));
    let unchanged = fetch_row(&pool, "after-failure").await.unwrap();
    assert_eq!(unchanged.use_count, existing.use_count);
    assert_eq!(unchanged.updated_at, existing.updated_at);
    assert_eq!(row_count(&pool).await, 1);
    pool.close().await;
}

#[tokio::test]
async fn concurrent_upserts_collapse_to_one_row_and_one_insert_report() {
    let temp = tempfile::tempdir().unwrap();
    let pool = file_pool(&temp.path().join("concurrent.db"), 8).await;
    migrate(&pool).await;

    let barrier = Arc::new(tokio::sync::Barrier::new(8));
    let mut tasks = Vec::new();
    for i in 0..8 {
        let pool = pool.clone();
        let barrier = barrier.clone();
        tasks.push(tokio::spawn(async move {
            let id = format!("capture-{i}");
            let content = "shared concurrent payload";
            let hash = content_hash(ClipboardKind::Text, content);
            let item = sample_item(&id, content, &hash);
            barrier.wait().await;
            upsert_item(&pool, &item).await.unwrap()
        }));
    }

    let mut results = Vec::new();
    for task in tasks {
        results.push(task.await.unwrap());
    }

    let inserted = results.iter().filter(|r| !r.deduplicated).count();
    assert_eq!(inserted, 1);
    assert!(results.iter().all(|r| r.id == results[0].id));
    assert_eq!(row_count(&pool).await, 1);
    let row = fetch_row(&pool, &results[0].id).await.unwrap();
    assert_eq!(row.use_count, 8);
    pool.close().await;
}

#[tokio::test]
async fn caller_pool_external_pool_and_closed_pool_boundaries_hold() {
    let temp = tempfile::tempdir().unwrap();
    let db_path = temp.path().join("shared.db");
    let pool_a = file_pool(&db_path, 2).await;
    migrate(&pool_a).await;
    let pool_b = file_pool(&db_path, 2).await;

    let content = "cross pool content";
    let hash = content_hash(ClipboardKind::Text, content);
    let first = upsert_item(&pool_a, &sample_item("from-a", content, &hash))
        .await
        .unwrap();
    assert!(!first.deduplicated);

    // A separate caller pool on the same file sees the row and deduplicates it.
    let from_b = upsert_item(&pool_b, &sample_item("from-b", content, &hash))
        .await
        .unwrap();
    assert_eq!(
        from_b,
        UpsertResult {
            id: "from-a".to_owned(),
            deduplicated: true,
        }
    );
    assert_eq!(row_count(&pool_a).await, 1);
    assert_eq!(row_count(&pool_b).await, 1);

    // An unrelated database file never receives writes from the caller pool's operations.
    let other_pool = file_pool(&temp.path().join("other.db"), 2).await;
    migrate(&other_pool).await;
    let in_other = upsert_item(&other_pool, &sample_item("other-db", content, &hash))
        .await
        .unwrap();
    assert!(!in_other.deduplicated);
    assert_eq!(row_count(&other_pool).await, 1);
    assert_eq!(row_count(&pool_a).await, 1);

    pool_a.close().await;
    assert_eq!(row_count(&pool_b).await, 1);
    pool_b.close().await;

    let err = upsert_item(&pool_b, &sample_item("after-close", content, &hash))
        .await
        .unwrap_err();
    assert!(matches!(err, sqlx::Error::PoolClosed));
    let err = insert_item(&pool_b, &sample_item("after-close", content, &hash))
        .await
        .unwrap_err();
    assert!(matches!(err, sqlx::Error::PoolClosed));

    pool_b.close().await;
    other_pool.close().await;
}

#[allow(dead_code)]
fn compile_time_contract(pool: &SqlitePool, item: &CaptureItem<'_>) {
    use std::future::Future;
    fn assert_upsert<F: Future<Output = Result<UpsertResult, sqlx::Error>>>(_: F) {}
    assert_upsert(upsert_item(pool, item));
    assert_upsert(upsert_item_with_groups(
        pool,
        item,
        std::iter::empty::<&str>(),
    ));
    let _: chrono::DateTime<Utc> = item.created_at;
    let _: Option<&str> = item.group_id;
}

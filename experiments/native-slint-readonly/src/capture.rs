//! Synthetic-only capture boundary. No application paths or external payload arguments.
mod guest;
mod selection;
pub(crate) use guest::{existing, interact, paired, resident, run};

pub(crate) fn seed_pair() -> Result<()> {
    reader::require_guest()?;
    let root = PathBuf::from(std::env::var_os("RUNNER_TEMP").ok_or("missing runner temp")?);
    if !root.is_absolute() {
        return Err("invalid runner temp".into());
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    let profile = rt.block_on(Profile::create(&root))?;
    selection::existing_file(&root, profile.0.path())?;
    let path = profile.0.keep();
    println!(
        "PAIR_FIXTURE {}",
        path.file_name()
            .and_then(|s| s.to_str())
            .ok_or("fixture name")?
    );
    Ok(())
}

use crate::reader::{self, Page};
use chrono::Utc;
use paste3000_core::{
    detect::detect_text_sub_kind,
    history_query::ClipboardItemQuery,
    history_write::{content_hash, upsert_item, CaptureItem, UpsertResult},
    secrets::contains_secret,
    ClipboardKind, Platform,
};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
    SqlitePool,
};
use std::{
    error::Error,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

// The borrow prevents a second host session during a restart. The lab never
// resolves application profiles or accepts a database path from the caller.
struct Profile(TempDir);
struct Session<'a> {
    pool: SqlitePool,
    _owner: &'a mut Profile,
}

impl Profile {
    fn path(&self) -> PathBuf {
        self.0.path().join("synthetic.sqlite3")
    }

    async fn create(runner: &Path) -> Result<Self> {
        let mut profile = Self(
            tempfile::Builder::new()
                .prefix("paste3000-m2-")
                .tempdir_in(runner)?,
        );
        std::fs::File::create_new(profile.path())?;
        let session = profile.open().await?;
        sqlx::migrate!("../../src-tauri/migrations")
            .run(&session.pool)
            .await?;
        reader::fixture::seed(&session.pool, 10_000).await?;
        session.close().await;
        Ok(profile)
    }

    async fn open(&mut self) -> Result<Session<'_>> {
        let path = self.path();
        reader::own_file(self.0.path(), &path)?;
        let options = SqliteConnectOptions::new()
            .filename(path)
            .create_if_missing(false)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await?;
        Ok(Session { pool, _owner: self })
    }
}
impl Session<'_> {
    async fn close(self) {
        self.pool.close().await;
    }
}

// Apply the guest privacy policy before hashing and never notify on error.
async fn ingest(
    pool: &SqlitePool,
    id: &str,
    text: &str,
    notify: impl FnOnce(UpsertResult),
) -> Result<()> {
    if text.len() > 4096 || text.trim().is_empty() || contains_secret(text) {
        return Ok(());
    }
    let now = Utc::now();
    let summary: String = text.trim().chars().take(256).collect();
    let hash = content_hash(ClipboardKind::Text, text);
    let item = CaptureItem {
        id,
        kind: ClipboardKind::Text,
        sub_kind: detect_text_sub_kind(text),
        content: text,
        content_hash: &hash,
        search_text: Some(text),
        summary: Some(&summary),
        group_id: None,
        source_app_id: None,
        file_types: None,
        size: Some(text.len() as i64),
        width: None,
        height: None,
        use_count: 1,
        is_favorite: false,
        is_pinned: false,
        is_sensitive: false,
        platform: Platform::Windows,
        note: None,
        created_at: now,
        updated_at: now,
    };
    let committed = upsert_item(pool, &item).await?;
    notify(committed);
    Ok(())
}

async fn signal_page(pool: &SqlitePool) -> Result<Page> {
    reader::page(
        pool,
        &ClipboardItemQuery {
            keyword: Some("signal".into()),
            ..Default::default()
        },
    )
    .await
}

async fn verify_saved(pool: &SqlitePool, alpha: &str, beta: &str) -> Result<()> {
    let uses: Vec<(String, i64)> = sqlx::query_as(
        "SELECT id, use_count FROM clipboard_items WHERE id IN (?, ?) ORDER BY use_count DESC",
    )
    .bind(alpha)
    .bind(beta)
    .fetch_all(pool)
    .await?;
    let total: i64 = sqlx::query_scalar("SELECT count(*) FROM clipboard_items")
        .fetch_one(pool)
        .await?;
    if uses != [(alpha.to_owned(), 2), (beta.to_owned(), 1)]
        || total != 10_002
        || signal_page(pool).await?.total != 2
    {
        return Err("capture identity, FTS or use count mismatch".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_committed_items_refresh_and_reopen_with_the_same_identity() {
        let root = tempfile::tempdir().unwrap();
        let mut profile = Profile::create(root.path()).await.unwrap();
        let session = profile.open().await.unwrap();
        let mut events = Vec::new();
        let pool = &session.pool;
        for (id, text) in [
            ("a", "Paste3000 signal alpha"),
            ("b", "Paste3000 signal beta"),
            ("c", "Paste3000 signal alpha"),
        ] {
            ingest(pool, id, text, |event| events.push(event))
                .await
                .unwrap();
            let last = events.last().unwrap();
            let view = signal_page(pool).await.unwrap();
            assert!(view.rows.iter().any(|row| row.id == last.id));
        }
        assert_eq!(events.len(), 3);
        assert_eq!(events[2].id, "a");
        assert!(events[2].deduplicated);
        for text in [
            "   ",
            "",
            &"a".repeat(4097),
            &["client", "_secret = abcdefghijklmnopqrstuvwxyz123456"].concat(),
        ] {
            ingest(pool, "x", text, |_| panic!("unexpected refresh"))
                .await
                .unwrap();
        }
        assert_eq!(signal_page(pool).await.unwrap().total, 2);
        let stale = pool.clone();
        session.close().await;
        assert!(stale.is_closed());
        assert!(ingest(&stale, "d", "Paste3000 signal delta", |_| panic!(
            "false success"
        ))
        .await
        .is_err());
        let restarted = profile.open().await.unwrap();
        verify_saved(&restarted.pool, "a", "b").await.unwrap();
        restarted.close().await;
    }

    #[tokio::test]
    async fn missing_fixture_never_creates_an_empty_replacement() {
        let root = tempfile::tempdir().unwrap();
        let mut profile = Profile::create(root.path()).await.unwrap();
        let path = profile.path();
        let moved = path.with_extension("offline");
        std::fs::rename(&path, &moved).unwrap();
        assert!(profile.open().await.is_err());
        assert!(!path.exists());
    }
}

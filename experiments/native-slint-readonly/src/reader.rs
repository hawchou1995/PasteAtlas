//! Guest-only history reader. The SQLite raw rows cannot escape this module.
use chrono::{DateTime, Utc};
use paste3000_core::{
    group_read,
    history_query::{ClipboardItemQuery, PreparedHistoryQuery},
    history_read::{self, HistoryListRow},
    history_view::redact_list_summary,
    ClipboardKind,
};
use sqlx::{sqlite::{SqliteConnectOptions, SqlitePoolOptions}, SqlitePool};
use std::{error::Error, path::{Path, PathBuf}};
use tempfile::TempDir;

pub(super) mod fixture {
    include!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../crates/paste-core/tests/support/native_fixture.rs"));
}

type Result<T> = std::result::Result<T, Box<dyn Error>>;

pub fn require_guest() -> Result<()> {
    if cfg!(windows)
        && std::env::var("GITHUB_ACTIONS").as_deref() == Ok("true")
        && std::env::var("RUNNER_ENVIRONMENT").as_deref() == Ok("github-hosted")
        && std::env::var("RUNNER_OS").as_deref() == Ok("Windows")
    {
        Ok(())
    } else {
        Err("native readonly lab requires a disposable GitHub-hosted Windows guest".into())
    }
}

/// Deliberate allowlist. No content, hash, note, source path, thumbnail,
/// search index, icon path, resource path, or HTML/RTF source can escape.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayRow {
    pub id: String,
    pub kind: ClipboardKind,
    pub summary: String,
    pub favorite: bool,
    pub pinned: bool,
    pub sensitive: bool,
    pub created: String,
}

fn display_row(raw: HistoryListRow<DateTime<Utc>>) -> DisplayRow {
    let mut summary = raw.summary;
    // The experimental guest has no settings or authorization toggle;
    // always apply the exact production text-summary mask with redaction on.
    redact_list_summary(&mut summary, raw.kind, raw.is_sensitive, true);
    if raw.is_sensitive && raw.kind != ClipboardKind::Text {
        summary = None;
    }
    DisplayRow {
        id: raw.id,
        kind: raw.kind,
        summary: summary.unwrap_or_else(|| "[summary unavailable]".into()),
        favorite: raw.is_favorite,
        pinned: raw.is_pinned,
        sensitive: raw.is_sensitive,
        created: raw.created_at.format("%Y-%m-%d %H:%M").to_string(),
    }
}

#[derive(Debug)]
pub struct DisplayGroup {
    pub id: String,
    pub name: String,
    pub hidden: bool,
}
pub struct Page {
    pub rows: Vec<DisplayRow>,
    pub total: i64,
    pub has_more: bool,
}

/// The reader accepts no externally supplied database path. It creates an
/// exclusively owned fixture directory under the runner's temp root, seeds
/// a closed DB, and opens only that exact regular file in read-only mode.
pub struct Reader {
    pool: SqlitePool,
    original: Vec<u8>,
    path: PathBuf,
    _owned: TempDir,
}

pub(super) fn own_file(directory: &Path, file: &Path) -> Result<()> {
    let meta = file.symlink_metadata()?;
    if !meta.file_type().is_file() || meta.file_type().is_symlink()
        || file.canonicalize()?.parent() != Some(directory.canonicalize()?.as_path())
        || file.file_name().and_then(|n|n.to_str()) != Some("synthetic.sqlite3")
    {
        return Err("not the fresh controlled fixture file".into());
    }
    Ok(())
}

pub(super) async fn page(pool:&SqlitePool, q: &ClipboardItemQuery) -> Result<Page> {
    if !(1..=50).contains(&q.limit) || !(0..=20_000).contains(&q.offset)
        || q.keyword.as_ref().is_some_and(|s| s.chars().count()>256)
    { return Err("query bounds exceeded".into()); }
    let prepared=PreparedHistoryQuery::new(q);
    let rows=history_read::fetch_history_list_page::<DateTime<Utc>>(pool,&prepared).await?
        .into_iter().map(display_row).collect::<Vec<_>>();
    let total=history_read::count_history_list(pool,&prepared).await?;
    let has_more=q.offset+(rows.len() as i64)<total;
    Ok(Page{rows,total,has_more})
}

impl Reader {
    pub async fn create(count: usize) -> Result<Self> {
        require_guest()?;
        if !fixture::COUNTS.contains(&count) {
            return Err("unsupported synthetic fixture size".into());
        }
        let runner = PathBuf::from(std::env::var("RUNNER_TEMP")?).canonicalize()?;
        let owned = tempfile::Builder::new().prefix("paste3000-native-readonly-").tempdir_in(&runner)?;
        let path = owned.path().join("synthetic.sqlite3");
        if path.exists() { return Err("fixture file already present".into()); }
        let writer = SqlitePoolOptions::new().max_connections(1)
            .connect_with(SqliteConnectOptions::new().filename(&path).create_if_missing(true).foreign_keys(true)).await?;
        sqlx::migrate!("../../src-tauri/migrations").run(&writer).await?;
        fixture::seed(&writer, count).await?;
        writer.close().await;
        own_file(owned.path(), &path)?;
        let original = std::fs::read(&path)?;
        let pool = SqlitePoolOptions::new().max_connections(1)
            .connect_with(SqliteConnectOptions::new().filename(&path)
                .read_only(true).create_if_missing(false).foreign_keys(true)).await?;
        sqlx::query("PRAGMA query_only=ON").execute(&pool).await?;
        Ok(Self {pool,original,path,_owned:owned})
    }

    pub async fn page(&self, q: &ClipboardItemQuery) -> Result<Page> {
        page(&self.pool, q).await
    }
    pub async fn find(&self,id:&str)->Result<Option<DisplayRow>> {
        Ok(history_read::find_history_list_item::<DateTime<Utc>>(&self.pool,id).await?.map(display_row))
    }
    pub async fn groups(&self)->Result<Vec<DisplayGroup>> {
        Ok(group_read::fetch_groups::<DateTime<Utc>>(&self.pool).await?.into_iter()
            .map(|g| DisplayGroup{id:g.id,name:g.name,hidden:g.is_hidden}).collect())
    }
    async fn readonly_probe(&self)->Result<()> {
        let query_only: (i64,)=sqlx::query_as("PRAGMA query_only").fetch_one(&self.pool).await?;
        if query_only.0!=1 {return Err("query_only disabled".into());}
        // A synthetic no-op mutation must still be refused by SQLite.
        let error=sqlx::query("UPDATE clipboard_groups SET name=name WHERE id='visible'")
            .execute(&self.pool).await.expect_err("read-only database permitted update");
        let code=error.as_database_error().and_then(|e|e.code());
        if !code.as_deref().is_some_and(|c| c=="8" || c=="SQLITE_READONLY") {
            return Err(format!("unexpected SQLite write rejection: {error}").into());
        }
        Ok(())
    }

    pub async fn finish(self)->Result<()> {
        self.pool.close().await;
        own_file(self._owned.path(), &self.path)?;
        if std::fs::read(&self.path)?!=self.original {return Err("fixture bytes changed during readonly session".into());}
        Ok(())
    }
}

pub async fn contract()->Result<()> {
    for count in fixture::COUNTS {
        let reader=Reader::create(count).await?;
        for q in fixture::cases() {
            let (ids,total)=fixture::expected(count,&q);
            let page=reader.page(&q).await?;
            assert_eq!(page.rows.iter().map(|r|r.id.as_str()).collect::<Vec<_>>(),ids.iter().map(String::as_str).collect::<Vec<_>>());
            assert_eq!(page.total,total);
            assert_eq!(page.has_more,q.offset+(ids.len() as i64)<total);
            for row in &page.rows {
                assert!(!row.summary.contains("RAW-FIXTURE-"));
                assert!(!row.summary.contains("secret!!"));
            }
        }
        let groups=reader.groups().await?;
        assert_eq!(groups.iter().map(|g|(g.id.as_str(),g.hidden)).collect::<Vec<_>>(),[("visible",false),("hidden",true)]);
        let secret=(0..count).find(|&i|fixture::sensitive(i)).expect("secret fixture");
        let secret=reader.find(&fixture::id(secret)).await?.expect("known fixture");
        assert_eq!(secret.summary,"********");
        assert!(reader.find("missing-fixture").await?.is_none());
        reader.readonly_probe().await?;
        reader.finish().await?;
        println!("PASS fixture rows={count} cases={} groups=2 masked-summary readonly bytes-identical",fixture::cases().len());
    }
    Ok(())
}

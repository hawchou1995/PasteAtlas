//! Both executables use this exact query, notification registration and timing code.
use chrono::{DateTime, Utc};
use paste3000_core::{
    history_query::{ClipboardItemQuery, PreparedHistoryQuery},
    history_read,
    history_view::redact_list_summary,
    ClipboardKind,
};
use sqlx::{
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
    SqlitePool,
};
use std::{
    env,
    error::Error,
    io::Write,
    path::{Path, PathBuf},
    time::Instant,
};
use windows_sys::Win32::{
    System::DataExchange::{AddClipboardFormatListener, RemoveClipboardFormatListener},
    UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE},
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn mode(args: &[String]) -> Result<bool> {
    match args {
        [s] if s == "--guest-pair" => Ok(false),
        [s] if s == "--guest-pair-soak" => Ok(true),
        _ => Err("expected paired guest mode".into()),
    }
}
fn fixture(root: &Path, dir: &Path) -> Result<PathBuf> {
    let dir = dir.canonicalize()?;
    let suffix = dir
        .file_name()
        .and_then(|s| s.to_str())
        .and_then(|s| s.strip_prefix("paste3000-m2-"))
        .unwrap_or_default();
    if dir.parent() != Some(root.canonicalize()?.as_path())
        || suffix.len() != 6
        || !suffix.bytes().all(|c| c.is_ascii_alphanumeric())
    {
        return Err("invalid paired directory".into());
    }
    let db = dir.join("synthetic.sqlite3");
    if !db.symlink_metadata()?.file_type().is_file()
        || db.canonicalize()?.parent() != Some(dir.as_path())
    {
        return Err("invalid paired database".into());
    }
    Ok(db)
}
fn file() -> Result<PathBuf> {
    let root = PathBuf::from(env::var_os("RUNNER_TEMP").ok_or("missing guest root")?);
    if !root.is_absolute() {
        return Err("invalid guest root".into());
    }
    fixture(&root, &env::current_dir()?)
}
pub fn guard() -> Result<bool> {
    if env::var("GITHUB_ACTIONS").as_deref() != Ok("true")
        || env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
        || env::var("RUNNER_OS").as_deref() != Ok("Windows")
    {
        return Err("Windows disposable guest required".into());
    }
    let soak = mode(&env::args().skip(1).collect::<Vec<_>>())?;
    file()?;
    Ok(soak)
}

// Both UI threads pump messages. A stock message-only window observes OS
// notifications without opening or reading the clipboard in either benchmark.
struct Registration(usize);
impl Registration {
    fn start() -> Result<Self> {
        use std::ptr::{null, null_mut};
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                windows_sys::w!("STATIC"),
                null(),
                0,
                0,
                0,
                0,
                0,
                HWND_MESSAGE,
                null_mut(),
                null_mut(),
                null(),
            )
        };
        if hwnd.is_null() {
            return Err("benchmark window failed".into());
        }
        if unsafe { AddClipboardFormatListener(hwnd) } == 0 {
            unsafe { DestroyWindow(hwnd) };
            return Err("benchmark listener failed".into());
        }
        Ok(Self(hwnd as usize))
    }
}
impl Drop for Registration {
    fn drop(&mut self) {
        unsafe {
            RemoveClipboardFormatListener(self.0 as _);
            DestroyWindow(self.0 as _);
        }
    }
}

pub struct Round {
    pub rows: Vec<String>,
    index: usize,
    start: Instant,
    ready_ms: f64,
    _listener: Registration,
    pool: SqlitePool,
    rt: tokio::runtime::Runtime,
}
async fn page(pool: &SqlitePool, search: bool) -> Result<Vec<String>> {
    let query = ClipboardItemQuery {
        keyword: search.then(|| "needle".to_owned()),
        ..Default::default()
    };
    let q = PreparedHistoryQuery::new(&query);
    let rows = history_read::fetch_history_list_page::<DateTime<Utc>>(pool, &q).await?;
    let total = history_read::count_history_list(pool, &q).await?;
    if rows.len() != 20
        || total != if search { 1429 } else { 10000 }
        || rows.iter().any(|r| !r.id.starts_with("fixture-"))
    {
        return Err("paired history mismatch".into());
    }
    let mut summaries = Vec::with_capacity(20);
    for row in rows {
        let mut summary = row.summary;
        redact_list_summary(&mut summary, row.kind, row.is_sensitive, true);
        if row.is_sensitive && row.kind != ClipboardKind::Text {
            summary = None;
        }
        let summary = summary.unwrap_or_else(|| "[summary unavailable]".to_owned());
        if summary.len() > 256 || summary.contains("RAW-FIXTURE-") || summary.contains("secret!!") {
            return Err("unmasked fixture".into());
        }
        summaries.push(summary);
    }
    summaries.truncate(2);
    Ok(summaries)
}
impl Round {
    pub fn open(index: usize, started: Instant) -> Result<Self> {
        guard()?;
        if index >= 3 {
            return Err("invalid paired round".into());
        }
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        let options = SqliteConnectOptions::new()
            .filename(file()?)
            .read_only(true)
            .create_if_missing(false);
        let pool = rt.block_on(
            SqlitePoolOptions::new()
                .max_connections(1)
                .connect_with(options),
        )?;
        let listener = Registration::start()?;
        let ready_ms = started.elapsed().as_secs_f64() * 1000.;
        eprintln!("PAIR_STAGE query");
        let rows = rt.block_on(page(&pool, false))?;
        Ok(Self {
            rows,
            index,
            start: started,
            ready_ms,
            _listener: listener,
            pool,
            rt,
        })
    }
    pub fn drawn(&self) -> Result<()> {
        let frame = self.start.elapsed().as_secs_f64() * 1000.;
        let mut fts = Vec::with_capacity(10);
        for _ in 0..10 {
            let start = Instant::now();
            self.rt.block_on(page(&self.pool, true))?;
            fts.push(start.elapsed().as_secs_f64() * 1000.);
        }
        println!(
            "PAIR_SAMPLE {}",
            serde_json::json!({"round":self.index,"readyMs":self.ready_ms,"firstFrameMs":frame,"ftsMs":fts})
        );
        std::io::stdout().flush()?;
        Ok(())
    }
}
impl Drop for Round {
    fn drop(&mut self) {
        self.rt.block_on(self.pool.close());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn paired_benchmark_never_accepts_an_external_database() {
        let runner = tempfile::tempdir().unwrap();
        let path = runner.path().join("paste3000-m2-abc123");
        std::fs::create_dir(&path).unwrap();
        assert!(fixture(runner.path(), &path).is_err());
        let db = path.join("synthetic.sqlite3");
        std::fs::File::create_new(&db).unwrap();
        assert_eq!(
            fixture(runner.path(), &path).unwrap(),
            db.canonicalize().unwrap()
        );
        let other = tempfile::tempdir().unwrap();
        assert!(fixture(other.path(), &path).is_err());
        std::fs::File::create_new(runner.path().join("synthetic.sqlite3")).unwrap();
        assert!(fixture(runner.path(), runner.path()).is_err());
    }
    #[test]
    fn only_two_benchmark_modes_are_valid() {
        assert_eq!(mode(&["--guest-pair".to_owned()]).unwrap(), false);
        assert_eq!(mode(&["--guest-pair-soak".to_owned()]).unwrap(), true);
        assert!(mode(&[]).is_err());
        assert!(mode(&["--guest-pair".to_owned(), "prod.db".to_owned()]).is_err());
        assert!(mode(&["--guest-pair-other".to_owned()]).is_err());
    }
}

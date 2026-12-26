use super::{content_hash, ClipboardKind, Result, SqlitePool};
use crate::{guest_clipboard::Sample, reader};
use std::path::{Path, PathBuf};

// Slint supplies only the key. Revalidate the current row, never the preview.
pub(super) async fn resolve(pool: &SqlitePool, key: &str) -> Result<String> {
    let expected = match key {
        "m2-a" => Sample::Alpha,
        "m2-unicode" => Sample::Unicode,
        _ => return Err("unexpected selection".into()),
    };
    let (text, hash): (String, String) = sqlx::query_as(
        "SELECT content, content_hash FROM clipboard_items
         WHERE id = ? AND kind = 'text' AND is_sensitive = 0
         AND sub_kind IS NULL AND length(CAST(content AS BLOB)) <= 256",
    )
    .bind(key)
    .fetch_one(pool)
    .await?;
    if text != expected.text() || hash != content_hash(ClipboardKind::Text, &text) {
        return Err("captured row changed".into());
    }
    Ok(text)
}

// No CLI profile parameter. A fresh benchmark child inherits its parent's
// working directory and can only open the closed, synthetic file read-only.
pub(super) fn existing_file(runner: &Path, dir: &Path) -> Result<PathBuf> {
    let dir = dir.canonicalize()?;
    let suffix = dir
        .file_name()
        .and_then(|n| n.to_str())
        .and_then(|s| s.strip_prefix("paste3000-m2-"))
        .unwrap_or_default();
    if dir.parent() != Some(runner.canonicalize()?.as_path())
        || suffix.len() != 6
        || !suffix.bytes().all(|c| c.is_ascii_alphanumeric())
    {
        return Err("unexpected existing fixture directory".into());
    }
    let file = dir.join("synthetic.sqlite3");
    reader::own_file(&dir, &file)?;
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::capture::{ingest, Profile};

    #[tokio::test]
    async fn selection_requires_a_current_authorized_fixture_row() {
        let root = tempfile::tempdir().unwrap();
        let mut profile = Profile::create(root.path()).await.unwrap();
        let session = profile.open().await.unwrap();
        let pool = &session.pool;
        let alpha = Sample::Alpha.text();
        ingest(pool, "m2-a", alpha, |_| {}).await.unwrap();
        assert_eq!(resolve(pool, "m2-a").await.unwrap(), alpha);
        for key in ["", "fixture-00002", "m2-b", "m2-a' OR 1=1"] {
            assert!(resolve(pool, key).await.is_err());
        }
        sqlx::query("UPDATE clipboard_items SET is_sensitive = 1 WHERE id = 'm2-a'")
            .execute(pool)
            .await
            .unwrap();
        assert!(resolve(pool, "m2-a").await.is_err());
        sqlx::query(
            "UPDATE clipboard_items SET is_sensitive = 0, content = 'changed' WHERE id = 'm2-a'",
        )
        .execute(pool)
        .await
        .unwrap();
        assert!(resolve(pool, "m2-a").await.is_err());
        sqlx::query(
            "UPDATE clipboard_items SET content = ?, content_hash = 'stale' WHERE id = 'm2-a'",
        )
        .bind(alpha)
        .execute(pool)
        .await
        .unwrap();
        assert!(resolve(pool, "m2-a").await.is_err());
        session.close().await;
    }

    #[test]
    fn existing_database_is_only_the_owned_child_of_runner_temp() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let dir = tempfile::Builder::new()
            .prefix("paste3000-m2-")
            .tempdir_in(root.path())
            .unwrap();
        let db = dir.path().join("synthetic.sqlite3");
        assert!(existing_file(root.path(), dir.path()).is_err());
        std::fs::File::create_new(&db).unwrap();
        assert_eq!(
            existing_file(root.path(), dir.path()).unwrap(),
            db.canonicalize().unwrap()
        );
        assert!(existing_file(other.path(), dir.path()).is_err());
        let unrelated = tempfile::tempdir_in(root.path()).unwrap();
        std::fs::File::create_new(unrelated.path().join("synthetic.sqlite3")).unwrap();
        assert!(existing_file(root.path(), unrelated.path()).is_err());
    }
}

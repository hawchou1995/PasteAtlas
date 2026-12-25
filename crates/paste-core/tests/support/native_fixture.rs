// Test-only deterministic fixture shared by the Tauri and native guest tests.
use chrono::{DateTime, Utc};
use paste3000_core::history_query::{ClipboardGroupFilter, ClipboardItemQuery};
use paste3000_core::{ClipboardItemSort, ClipboardKind};
use sqlx::SqlitePool;

pub const COUNTS: [usize; 3] = [100, 1_000, 10_000];
pub const PAGE_SIZE: i64 = 20;

fn kind(i: usize) -> ClipboardKind {
    match i % 5 {
        0 => ClipboardKind::Image,
        1 => ClipboardKind::Files,
        _ => ClipboardKind::Text,
    }
}
fn group(i: usize) -> Option<&'static str> {
    match i % 3 {
        0 => Some("visible"),
        1 => Some("hidden"),
        _ => None,
    }
}
fn favorite(i: usize) -> bool { i % 7 == 0 }
fn pinned(i: usize) -> bool { i % 17 == 0 }
fn use_count(i: usize) -> i64 { (i % 11 + 1) as i64 }
fn created(i: usize) -> i64 { 1_700_000_000 + i as i64 }
fn updated(i: usize) -> i64 { created(i) + (i % 3) as i64 }
fn search(i: usize) -> String {
    format!("Fixture {i:05}{}{}",
        if i % 7 == 0 { " needle" } else { "" },
        if i % 11 == 0 { " xy" } else { "" })
}
pub fn sensitive(i: usize) -> bool { kind(i) == ClipboardKind::Text && i % 19 == 0 }
pub fn id(i: usize) -> String { format!("fixture-{i:05}") }

pub async fn seed(pool: &SqlitePool, count: usize) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    let ts = DateTime::<Utc>::from_timestamp(created(0), 0).unwrap();
    for (id, name, hidden, order) in [("visible","Fixture Visible",false,0),("hidden","Fixture Hidden",true,1)] {
        sqlx::query("INSERT INTO clipboard_groups(id,name,icon,is_hidden,sort_order,created_at,updated_at) VALUES(?,?,?,?,?,?,?)")
            .bind(id).bind(name).bind("fixture-icon").bind(hidden).bind(order)
            .bind(ts).bind(ts).execute(&mut *tx).await?;
    }
    for i in 0..count {
        let kind = kind(i);
        let sub_kind = match (kind, i % 3) {
            (ClipboardKind::Text, 0) => Some("html"),
            (ClipboardKind::Text, 1) => Some("rtf"),
            _ => None,
        };
        let summary = if sensitive(i) { "secret!!".to_owned() } else { search(i) };
        // Raw content is deliberately distinct from the UI summary, even for
        // text. It must never be read into or exposed by the native display.
        sqlx::query("INSERT INTO clipboard_items(id,kind,sub_kind,group_id,content,content_hash,search_text,summary,use_count,is_favorite,is_pinned,is_sensitive,platform,created_at,updated_at) VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
            .bind(id(i)).bind(kind).bind(sub_kind).bind(group(i))
            .bind(format!("RAW-FIXTURE-{i:05}"))
            .bind(format!("hash-{i}")).bind(search(i)).bind(summary)
            .bind(use_count(i)).bind(favorite(i)).bind(pinned(i)).bind(sensitive(i)).bind("windows")
            .bind(DateTime::<Utc>::from_timestamp(created(i), 0).unwrap())
            .bind(DateTime::<Utc>::from_timestamp(updated(i), 0).unwrap())
            .execute(&mut *tx).await?;
    }
    tx.commit().await
}

pub fn cases() -> Vec<ClipboardItemQuery> {
    let all = ClipboardItemQuery::default();
    vec![
        all.clone(),
        ClipboardItemQuery{ offset:20, ..all.clone() },
        ClipboardItemQuery{ offset:80, ..all.clone() },
        ClipboardItemQuery{ offset:20_000, ..all.clone() },
        ClipboardItemQuery{ group_id:Some("visible".into()), ..all.clone() },
        ClipboardItemQuery{ group_id:Some("hidden".into()), ..all.clone() },
        ClipboardItemQuery{ group:Some(ClipboardGroupFilter::Text), ..all.clone() },
        ClipboardItemQuery{ group:Some(ClipboardGroupFilter::Image), ..all.clone() },
        ClipboardItemQuery{ group:Some(ClipboardGroupFilter::Files), ..all.clone() },
        ClipboardItemQuery{ group:Some(ClipboardGroupFilter::Favorite), ..all.clone() },
        ClipboardItemQuery{ pinned:Some(true), ..all.clone() },
        ClipboardItemQuery{ keyword:Some("needle".into()), ..all.clone() },
        ClipboardItemQuery{ keyword:Some("xy".into()), ..all.clone() },
        ClipboardItemQuery{ keyword:Some("not-found".into()), ..all.clone() },
        ClipboardItemQuery{ group_id:Some("visible".into()), favorite:Some(true), sort:ClipboardItemSort::UseCount, ..all.clone() },
        ClipboardItemQuery{ sort:ClipboardItemSort::CreatedAt, ..all.clone() },
    ]
}

pub fn expected(count: usize, q: &ClipboardItemQuery) -> (Vec<String>, i64) {
    let (filter_kind, filter_favorite) = match q.group {
        Some(ClipboardGroupFilter::All) => (None,None),
        Some(ClipboardGroupFilter::Text) => (Some(ClipboardKind::Text),None),
        Some(ClipboardGroupFilter::Image) => (Some(ClipboardKind::Image),None),
        Some(ClipboardGroupFilter::Files) => (Some(ClipboardKind::Files),None),
        Some(ClipboardGroupFilter::Favorite) => (None,Some(true)),
        None => (q.kind,q.favorite),
    };
    let mut rows: Vec<_> = (0..count).filter(|&i|
        filter_kind.is_none_or(|k| k == kind(i)) &&
        filter_favorite.is_none_or(|f| f == favorite(i)) &&
        q.group_id.as_deref().is_none_or(|g| Some(g) == group(i)) &&
        q.pinned.is_none_or(|p| p == pinned(i)) &&
        q.keyword.as_deref().is_none_or(|word| search(i).contains(word))
    ).collect();
    rows.sort_by_key(|&i| std::cmp::Reverse((pinned(i), match q.sort {
        ClipboardItemSort::CreatedAt => created(i),
        ClipboardItemSort::UpdatedAt => updated(i),
        ClipboardItemSort::UseCount => use_count(i),
    },created(i))));
    let total = rows.len() as i64;
    (rows.into_iter().skip(q.offset as usize).take(q.limit as usize).map(id).collect(), total)
}

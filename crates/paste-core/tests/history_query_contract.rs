use paste3000_core::{ClipboardItemSort, ClipboardKind};
use paste3000_core::history_query::{ClipboardGroupFilter, ClipboardItemQuery};
use serde_json::json;

#[test]
fn history_query_default_json_contract_is_unchanged() {
    let q: ClipboardItemQuery = serde_json::from_value(json!({})).unwrap();
    assert_eq!(q.kind, None);
    assert_eq!(q.group_id, None);
    assert_eq!(q.favorite, None);
    assert_eq!(q.pinned, None);
    assert_eq!(q.group, None);
    assert_eq!(q.keyword, None);
    assert_eq!(q.sort, ClipboardItemSort::UpdatedAt);
    assert_eq!(q.limit, 20);
    assert_eq!(q.offset, 0);
    assert_eq!(serde_json::to_value(q).unwrap(), json!({
        "kind": null, "groupId": null, "favorite": null, "pinned": null,
        "group": null, "keyword": null, "sort": "updatedAtDesc", "limit": 20, "offset": 0
    }));
}

#[test]
fn existing_history_query_values_roundtrip_without_new_normalization() {
    let fixture = json!({
        "kind": "image", "groupId": "group's one", "favorite": false,
        "pinned": true, "group": "text", "keyword": " 中文%_ ",
        "sort": "useCountDesc", "limit": -1, "offset": 3
    });
    let q: ClipboardItemQuery = serde_json::from_value(fixture.clone()).unwrap();
    assert_eq!(q.kind, Some(ClipboardKind::Image));
    assert_eq!(q.group, Some(ClipboardGroupFilter::Text));
    assert_eq!(q.sort, ClipboardItemSort::UseCount);
    assert_eq!(serde_json::to_value(q).unwrap(), fixture);
    for (tag, group) in [
        ("all", ClipboardGroupFilter::All),
        ("text", ClipboardGroupFilter::Text),
        ("image", ClipboardGroupFilter::Image),
        ("files", ClipboardGroupFilter::Files),
        ("favorite", ClipboardGroupFilter::Favorite),
    ] {
        let q: ClipboardItemQuery = serde_json::from_value(json!({"group": tag})).unwrap();
        assert_eq!(q.group, Some(group));
    }
    assert!(serde_json::from_value::<ClipboardItemQuery>(json!({"group": "unknown"})).is_err());
}

#[cfg(feature = "sqlite-types")]
#[test]
fn list_and_count_share_bound_predicates_but_not_order_or_page() {
    use paste3000_core::history_query::{list_item_by_id_query, PreparedHistoryQuery};

    let q = ClipboardItemQuery {
        kind: Some(ClipboardKind::Image),
        favorite: Some(false),
        group: Some(ClipboardGroupFilter::Text),
        group_id: Some("group's one".to_owned()),
        pinned: Some(true),
        keyword: Some("unique keyword".to_owned()),
        sort: ClipboardItemSort::UseCount,
        limit: 5,
        offset: 3,
    };
    let prepared = PreparedHistoryQuery::new(&q);
    let page = prepared.page();
    let count = prepared.count();
    let page_sql = page.sql().as_str().to_owned();
    let count_sql = count.sql().as_str().to_owned();
    let page_where = page_sql.split_once(" WHERE 1 = 1").unwrap().1;
    let page_filters = page_where.split_once(" ORDER BY ").unwrap().0;
    let count_filters = count_sql.split_once(" WHERE 1 = 1").unwrap().1;
    assert_eq!(page_filters, count_filters);
    assert_eq!(page_filters.matches('?').count(), 4);
    assert!(page_filters.contains("clipboard_items_fts MATCH ?"));
    assert!(page_filters.contains("clipboard_items.kind = ?"));
    assert!(page_filters.contains("clipboard_items.group_id = ?"));
    assert!(page_filters.contains("clipboard_items.is_pinned = ?"));
    assert!(!page_filters.contains("is_favorite"));
    assert!(!page_sql.contains("group's one"));
    assert!(!page_sql.contains("unique keyword"));
    assert!(page_sql.ends_with(" ORDER BY clipboard_items.is_pinned DESC, clipboard_items.use_count DESC, clipboard_items.created_at DESC LIMIT ? OFFSET ?"));
    assert!(!count_sql.contains("ORDER BY"));
    assert!(!count_sql.contains("LIMIT"));
    assert!(!count_sql.contains("OFFSET"));

    let by_id = list_item_by_id_query("fixture'id");
    let by_id_sql = by_id.sql().as_str().to_owned();
    assert!(!by_id_sql.contains("fixture'id"));
    assert!(by_id_sql.ends_with(" WHERE clipboard_items.id = ?"));
    assert!(page_sql.starts_with(by_id_sql.split_once(" WHERE ").unwrap().0));
}

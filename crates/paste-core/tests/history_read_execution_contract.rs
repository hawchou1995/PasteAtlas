#[cfg(not(feature = "sqlite-types"))]
#[test]
fn history_query_stays_available_without_sqlite_execution_feature() {
    use paste3000_core::history_query::ClipboardItemQuery;
    let query = ClipboardItemQuery::default();
    assert_eq!(query.limit, 20);
}

#[cfg(feature = "sqlite-types")]
#[test]
fn shared_history_execution_exposes_typed_caller_owned_pool_contract() {
    use paste3000_core::history_query::PreparedHistoryQuery;
    use paste3000_core::history_read::{
        count_history_list, fetch_history_list_page, find_history_list_item, HistoryListRow,
    };
    use sqlx::{sqlite::SqliteRow, FromRow, SqlitePool};
    use std::future::Future;

    fn assert_typed_row<T: for<'r> FromRow<'r, SqliteRow> + Send + Unpin>() {}
    assert_typed_row::<HistoryListRow<String>>();

    fn assert_output<F, T>(_: F)
    where
        F: Future<Output = Result<T, sqlx::Error>>,
    {}

    // Compile the caller-side contract without creating a pool or runtime.
    // The host tests exercise the actual functions on its own migrated
    // synthetic database with its preexisting DateTime<Utc> timestamp codec.
    fn caller_owns_pool(pool: &SqlitePool, prepared: &PreparedHistoryQuery<'_>) {
        assert_output::<_, Vec<HistoryListRow<String>>>(
            fetch_history_list_page::<String>(pool, prepared),
        );
        assert_output::<_, i64>(count_history_list(pool, prepared));
        assert_output::<_, Option<HistoryListRow<String>>>(
            find_history_list_item::<String>(pool, "synthetic"),
        );
    }
    let _ = caller_owns_pool;
}

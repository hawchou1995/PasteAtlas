#[cfg(feature = "sqlite-types")]
#[test]
fn shared_group_reads_expose_typed_caller_owned_pool_contract() {
    use paste3000_core::group_read::{fetch_groups, max_group_sort_order, GroupReadRow};
    use sqlx::{sqlite::SqliteRow, FromRow, SqlitePool};
    use std::future::Future;

    fn assert_typed_row<T: for<'r> FromRow<'r, SqliteRow> + Send + Unpin>() {}
    assert_typed_row::<GroupReadRow<String>>();

    fn assert_output<F, T>(_: F)
    where
        F: Future<Output = Result<T, sqlx::Error>>,
    {
    }

    // The host regression tests use the caller's migrated database and
    // preexisting DateTime<Utc> codec. No pool/runtime needed for this contract.
    fn caller_owns_pool(pool: &SqlitePool) {
        assert_output::<_, Vec<GroupReadRow<String>>>(fetch_groups::<String>(pool));
        assert_output::<_, Option<i64>>(max_group_sort_order(pool));
    }
    let _ = caller_owns_pool;
}

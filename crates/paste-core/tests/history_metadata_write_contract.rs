#[cfg(feature = "sqlite-types")]
#[test]
fn metadata_write_contract_uses_caller_pool_and_preserves_typed_returns() {
    use paste3000_core::history_metadata::{
        mark_item_favorite, toggle_item_favorite, toggle_item_pinned, update_item_group,
    };
    use sqlx::SqlitePool;
    use std::future::Future;

    fn assert_output<F, T>(_: F)
    where
        F: Future<Output = Result<T, sqlx::Error>>,
    {}

    // Execution is exercised by the host's synthetic migrated DB tests.
    // This check needs neither its runtime nor a second database pool.
    fn caller_owns_pool(pool: &SqlitePool) {
        assert_output::<_, bool>(toggle_item_favorite(pool, "synthetic"));
        assert_output::<_, ()>(mark_item_favorite(pool, "synthetic"));
        assert_output::<_, bool>(toggle_item_pinned(pool, "synthetic"));
        assert_output::<_, ()>(update_item_group(pool, "synthetic", Some("group")));
        assert_output::<_, ()>(update_item_group(pool, "synthetic", None));
    }
    let _ = caller_owns_pool;
}

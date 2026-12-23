//! The routines' tables: every column with its `NOT NULL` and default, the
//! six indexes, and the unique index that keeps one automatic row per
//! routine, due time and starter.

use helmsmith_kernel::store::Store;

/// One column as `pragma_table_info` reads it: name, `NOT NULL`, default.
type Column = (String, bool, Option<String>);

async fn columns(store: &Store, table: &str) -> Vec<Column> {
    let rows: Vec<(String, i64, Option<String>)> = sqlx::query_as(
        "SELECT name, \"notnull\", dflt_value FROM pragma_table_info(?) ORDER BY cid",
    )
    .bind(table)
    .fetch_all(store.reader())
    .await
    .unwrap_or_else(|e| panic!("table info: {e}"));
    rows.into_iter()
        .map(|(name, not_null, default)| (name, not_null == 1, default))
        .collect()
}

fn col(name: &str, not_null: bool, default: Option<&str>) -> Column {
    (name.to_owned(), not_null, default.map(str::to_owned))
}

async fn insert_run(store: &Store, id: &str, started_by: &str, automatic: i64) -> u64 {
    sqlx::query(
        "INSERT INTO routine_runs (id, routine_id, label, flow_type, started_by, automatic, state, \
         due_at, created_at, updated_at) \
         VALUES (?, 'r1', 'Start of day', 'solo', ?, ?, 'not_run', '2027-01-11T13:50:00Z', \
         '2027-01-11T13:50:20Z', '2027-01-11T13:50:20Z') ON CONFLICT DO NOTHING",
    )
    .bind(id)
    .bind(started_by)
    .bind(automatic)
    .execute(store.writer())
    .await
    .unwrap_or_else(|e| panic!("insert: {e}"))
    .rows_affected()
}

#[tokio::test]
async fn the_routines_schema_is_there() {
    let store = Store::open_in_memory()
        .await
        .unwrap_or_else(|e| panic!("store: {e}"));
    assert_the_columns(&store).await;
    assert_the_indexes(&store).await;
    assert_the_rows(&store).await;
}

async fn assert_the_columns(store: &Store) {
    assert_eq!(
        columns(store, "routines").await,
        vec![
            col("id", true, None),
            col("spec_json", true, None),
            col("enabled", true, Some("1")),
            col("next_due_at", false, None),
            col("considered_until", false, None),
            col("changed_by", true, None),
            col("seen_at", false, None),
            col("runs_seen_until", false, None),
            col("created_at", true, None),
            col("updated_at", true, None),
        ]
    );
    assert_eq!(
        columns(store, "routine_runs").await,
        vec![
            col("id", true, None),
            col("routine_id", true, None),
            col("label", true, None),
            col("flow_type", true, None),
            col("started_by", true, None),
            col("automatic", true, None),
            col("state", true, None),
            col("due_at", false, None),
            col("started_at", false, None),
            col("first_missed", false, None),
            col("missed_count", true, Some("0")),
            col("intent_id", false, None),
            col("flow_run_id", false, None),
            col("flow_revision", false, None),
            col("goal_id", false, None),
            col("message_id", false, None),
            col("record_count", true, Some("0")),
            col("left_out", true, Some("0")),
            col("reason_code", false, None),
            col("reason", false, None),
            col("created_at", true, None),
            col("updated_at", true, None),
        ]
    );
}

async fn assert_the_indexes(store: &Store) {
    let indexes: Vec<(String, String)> = sqlx::query_as(
        "SELECT name, sql FROM sqlite_master WHERE type = 'index' AND tbl_name IN \
         ('routines', 'routine_runs') AND sql IS NOT NULL ORDER BY name",
    )
    .fetch_all(store.reader())
    .await
    .unwrap_or_else(|e| panic!("indexes: {e}"));
    let names: Vec<&str> = indexes.iter().map(|(n, _)| n.as_str()).collect();
    assert_eq!(
        names,
        [
            "routine_runs_counted",
            "routine_runs_due",
            "routine_runs_intent",
            "routine_runs_live",
            "routine_runs_missed",
            "routine_runs_routine",
        ]
    );
    let missed = indexes
        .iter()
        .find(|(n, _)| n == "routine_runs_missed")
        .map(|(_, sql)| sql.as_str())
        .unwrap_or_default();
    assert!(
        missed.contains("(routine_id, due_at, first_missed) WHERE state = 'missed'"),
        "{missed}"
    );
    let unique: Vec<(String, i64)> =
        sqlx::query_as("SELECT name, \"unique\" FROM pragma_index_list('routine_runs')")
            .fetch_all(store.reader())
            .await
            .unwrap_or_else(|e| panic!("index list: {e}"));
    // The primary key's own index aside, only routine_runs_due is unique.
    for (name, is_unique) in unique
        .iter()
        .filter(|(n, _)| !n.starts_with("sqlite_autoindex_"))
    {
        assert_eq!(
            *is_unique == 1,
            name == "routine_runs_due",
            "only routine_runs_due is unique, and it is: {name}"
        );
    }
    assert!(unique
        .iter()
        .any(|(n, u)| n == "routine_runs_due" && *u == 1));
}

async fn assert_the_rows(store: &Store) {
    // A row with only its NOT NULL columns takes the defaults.
    sqlx::query(
        "INSERT INTO routines (id, spec_json, changed_by, created_at, updated_at) \
         VALUES ('r1', '{}', 'api', '2027-01-10T12:00:00Z', '2027-01-10T12:00:00Z')",
    )
    .execute(store.writer())
    .await
    .unwrap_or_else(|e| panic!("routine: {e}"));
    let enabled: i64 = sqlx::query_scalar("SELECT enabled FROM routines WHERE id = 'r1'")
        .fetch_one(store.reader())
        .await
        .unwrap_or_else(|e| panic!("enabled: {e}"));
    assert_eq!(enabled, 1);
    assert_eq!(insert_run(store, "a", "schedule", 1).await, 1);
    let missed: i64 = sqlx::query_scalar("SELECT missed_count FROM routine_runs WHERE id = 'a'")
        .fetch_one(store.reader())
        .await
        .unwrap_or_else(|e| panic!("missed_count: {e}"));
    assert_eq!(missed, 0);

    // A second automatic row for the same routine, due time and starter is
    // refused, and ON CONFLICT DO NOTHING changes no row.
    let refused = sqlx::query(
        "INSERT INTO routine_runs (id, routine_id, label, flow_type, started_by, automatic, state, \
         due_at, created_at, updated_at) \
         VALUES ('b', 'r1', 'Start of day', 'solo', 'schedule', 1, 'not_run', \
         '2027-01-11T13:50:00Z', '2027-01-11T13:51:00Z', '2027-01-11T13:51:00Z')",
    )
    .execute(store.writer())
    .await;
    assert!(refused.is_err(), "a second automatic row is refused");
    assert_eq!(insert_run(store, "b", "schedule", 1).await, 0);

    // A different starter (a missed row and its catch-up), or a person's
    // row, both fit.
    assert_eq!(insert_run(store, "c", "catch_up", 1).await, 1);
    assert_eq!(insert_run(store, "d", "schedule", 0).await, 1);
    assert_eq!(insert_run(store, "e", "schedule", 0).await, 1);
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM routine_runs")
        .fetch_one(store.reader())
        .await
        .unwrap_or_else(|e| panic!("count: {e}"));
    assert_eq!(count, 4);
}

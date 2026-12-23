//! The store's database functions (ADR 0082): a fresh database gets exactly the functions this
//! list names, each answers a call, and a server below PostgreSQL 18 is refused before any DDL.
//!
//! A slice that adds a function adds it to [`FUNCTIONS`] with a call that exercises it, or
//! `every_function_is_created_and_answers` fails. Gated on `ADAM_TEST_POSTGRES_URL` like the
//! conformance suite (and failing instead of skipping under `ADAM_TEST_REQUIRE_DB=1`).
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod support;

use std::collections::BTreeSet;

use adam_core::Store;
use adam_error::{Classify, ErrorClass};
use adam_store_postgres::{MIN_SERVER_VERSION_NUM, PgStore, SCHEMA_VERSION};
use deadpool_postgres::Pool;

/// Every function of the store's schema: its name without the table prefix, its identity
/// arguments as `pg_get_function_identity_arguments` prints them, and a statement that calls it,
/// `{p}` standing for the prefix. Empty at slices P0 and P1 (P1 adds a column, not a function);
/// P2 adds the claim, P3 the `sched_at` function and the commit, P4 the journal append, P5 the
/// commit's body (the same function), and the later slices add theirs.
const FUNCTIONS: &[(&str, &str, &str)] = &[
    (
        "sched_at",
        "in_status text, in_wake_at timestamp with time zone, in_updated_at timestamp with time zone",
        "SELECT {p}sched_at('runnable', NULL, now())",
    ),
    (
        "claim_due",
        "in_agents text[], in_worker text, in_pinned boolean, in_busy uuid[], in_now timestamp with time zone, in_until timestamp with time zone, in_limit bigint",
        "SELECT * FROM {p}claim_due(ARRAY['nobody'], 'w', false, ARRAY[]::uuid[], now(), now(), 1)",
    ),
    (
        "journal_put",
        "in_run uuid, in_seq bigint, in_name text, in_ok boolean, in_payload jsonb, in_signature text, in_recorded_at timestamp with time zone",
        // A run that does not exist: the function answers with the foreign key's refusal, which
        // proves it ran. `SQLSTATE 23503` is checked by the caller below.
        "DO $$ BEGIN PERFORM * FROM {p}journal_put(gen_random_uuid(), 0, 'n', true, '{}', NULL, now()); EXCEPTION WHEN foreign_key_violation THEN NULL; END $$",
    ),
    (
        "activity",
        "in_agents text[], in_now timestamp with time zone",
        "SELECT * FROM {p}activity(ARRAY['nobody'], now())",
    ),
    (
        "activity_by_epoch",
        "in_agents text[], in_now timestamp with time zone",
        "SELECT * FROM {p}activity_by_epoch(ARRAY['nobody'], now())",
    ),
    (
        "activity_epochs",
        "in_agents text[]",
        "SELECT * FROM {p}activity_epochs(ARRAY['nobody'])",
    ),
    (
        "blob_stored",
        "in_digest text",
        "SELECT {p}blob_stored(repeat('0', 64))",
    ),
    (
        "body_list",
        "in_run uuid, in_generation uuid",
        "SELECT * FROM {p}body_list(gen_random_uuid(), gen_random_uuid())",
    ),
    (
        "commit_run",
        "in_id uuid, in_expected bigint, in_status text, in_state jsonb, in_wake_at timestamp with time zone, in_now timestamp with time zone, in_write_key text, in_head jsonb, in_has_body boolean, in_body_generation uuid, in_writer uuid, in_body_from integer, in_body_idx integer[], in_body_messages jsonb[], in_blobs text[]",
        "SELECT * FROM {p}commit_run(gen_random_uuid(), 1, 'runnable', '{}', NULL, now(), NULL, NULL, false, NULL, NULL, 0, '{}', '{}', '{}')",
    ),
    (
        "count_runs_exact",
        "in_agent text, in_statuses text[], in_since timestamp with time zone, in_scope text",
        "SELECT {p}count_runs_exact('a', NULL, NULL, 'c')",
    ),
    (
        "count_runs_prefix",
        "in_agent text, in_statuses text[], in_since timestamp with time zone, in_scope text, in_upper text",
        "SELECT {p}count_runs_prefix('a', NULL, NULL, 'c', 'd')",
    ),
    (
        "create_run",
        "in_id uuid, in_agent text, in_conversation_id text, in_parent_id uuid, in_status text, in_state jsonb, in_wake_at timestamp with time zone, in_now timestamp with time zone",
        "SELECT * FROM {p}create_run(gen_random_uuid(), 'a', NULL, NULL, 'runnable', '{}', NULL, now())",
    ),
    (
        "gc_body",
        "in_run uuid, in_keep uuid, in_before timestamp with time zone",
        "SELECT {p}gc_body(gen_random_uuid(), gen_random_uuid(), now())",
    ),
    (
        "get_blob",
        "in_digest text",
        "SELECT {p}get_blob(repeat('0', 64))",
    ),
    (
        "journal_get",
        "in_run uuid, in_seq bigint",
        "SELECT * FROM {p}journal_get(gen_random_uuid(), 0)",
    ),
    (
        "journal_list",
        "in_run uuid",
        "SELECT * FROM {p}journal_list(gen_random_uuid())",
    ),
    (
        "lease_until",
        "in_id uuid",
        "SELECT {p}lease_until(gen_random_uuid())",
    ),
    (
        "list_runs_exact",
        "in_agent text, in_statuses text[], in_since timestamp with time zone, in_after_at timestamp with time zone, in_after_id uuid, in_limit bigint, in_scope text",
        "SELECT * FROM {p}list_runs_exact('a', NULL, NULL, NULL, NULL, 10, 'c')",
    ),
    (
        "list_runs_prefix",
        "in_agent text, in_statuses text[], in_since timestamp with time zone, in_after_at timestamp with time zone, in_after_id uuid, in_limit bigint, in_scope text, in_upper text",
        "SELECT * FROM {p}list_runs_prefix('a', NULL, NULL, NULL, NULL, 10, 'c', 'd')",
    ),
    (
        "load_head",
        "in_id uuid",
        "SELECT * FROM {p}load_head(gen_random_uuid())",
    ),
    (
        "load_run",
        "in_id uuid",
        "SELECT * FROM {p}load_run(gen_random_uuid())",
    ),
    (
        "memory_recall",
        "in_scope text, in_audience text",
        "SELECT * FROM {p}memory_recall('s', 'a')",
    ),
    (
        "memory_record",
        "in_scope text, in_audience text, in_root_cause text, in_remedy text, in_rationale text, in_anchors jsonb, in_sources jsonb, in_review text, in_state text, in_created timestamp with time zone, in_updated timestamp with time zone, in_limit bigint",
        "SELECT * FROM {p}memory_record('s', 'a', 'rc', 'r', 'why', '[]', '[]', 'rv', 'active', now(), now(), 1)",
    ),
    (
        "memory_retire",
        "in_scope text, in_audience text, in_root_cause text, in_at timestamp with time zone",
        "SELECT * FROM {p}memory_retire('s', 'a', 'rc', now())",
    ),
    (
        "open_run",
        "in_agent text, in_conversation_id text",
        "SELECT * FROM {p}open_run('a', 'c')",
    ),
    (
        "purge_blobs",
        "in_before timestamp with time zone, in_limit bigint",
        "SELECT {p}purge_blobs(now(), 10)",
    ),
    (
        "purge_finished",
        "in_agent text, in_before timestamp with time zone, in_limit bigint",
        "SELECT * FROM {p}purge_finished('a', now(), 10)",
    ),
    (
        "push_claim_due",
        "in_agents text[], in_now timestamp with time zone, in_limit bigint, in_worker text, in_until timestamp with time zone",
        "SELECT * FROM {p}push_claim_due(ARRAY['a'], now(), 1, 'w', now())",
    ),
    (
        "push_commit",
        "in_run uuid, in_id text, in_expected bigint, in_state text, in_cursor jsonb, in_attempts integer, in_last_error text, in_next_attempt_at timestamp with time zone, in_now timestamp with time zone",
        "SELECT * FROM {p}push_commit(gen_random_uuid(), 'i', 1, 'done', '{}', 0, NULL, now(), now())",
    ),
    (
        "push_delete",
        "in_run uuid, in_id text",
        "SELECT {p}push_delete(gen_random_uuid(), 'i')",
    ),
    (
        "push_list",
        "in_run uuid",
        "SELECT * FROM {p}push_list(gen_random_uuid())",
    ),
    (
        "push_put",
        "in_run uuid, in_id text, in_agent text, in_owner text, in_config jsonb, in_cursor jsonb, in_now timestamp with time zone",
        "DO $$ BEGIN PERFORM * FROM {p}push_put(gen_random_uuid(), 'i', 'a', 'o', '{}', '{}', now()); EXCEPTION WHEN foreign_key_violation THEN NULL; END $$",
    ),
    (
        "put_blob",
        "in_digest text, in_bytes bytea, in_now timestamp with time zone",
        "SELECT {p}put_blob(repeat('0', 64), '\\x00', now())",
    ),
    (
        "release_lease",
        "in_id uuid, in_worker text",
        "SELECT {p}release_lease(gen_random_uuid(), 'w')",
    ),
    (
        "renew_lease",
        "in_id uuid, in_worker text, in_now timestamp with time zone, in_until timestamp with time zone",
        "SELECT {p}renew_lease(gen_random_uuid(), 'w', now(), now())",
    ),
    (
        "run_header",
        "in_id uuid",
        "SELECT * FROM {p}run_header(gen_random_uuid())",
    ),
];

/// A fresh prefix of the test's own, so no other store's functions match it.
fn prefix(label: &str) -> String {
    format!(
        "adam_{label}_{}_",
        &uuid::Uuid::new_v4().simple().to_string()[..12]
    )
}

/// The functions of the current schema whose name starts with `p`, as `name(arguments)` with the
/// prefix taken off.
async fn functions_in_schema(pool: &Pool, p: &str) -> BTreeSet<String> {
    let client = pool.get().await.unwrap();
    client
        .query(
            "SELECT substr(p.proname::text, length($1) + 1)
                    || '(' || pg_get_function_identity_arguments(p.oid) || ')'
               FROM pg_proc p
              WHERE p.pronamespace = to_regnamespace(current_schema())
                AND starts_with(p.proname::text, $1)",
            &[&p],
        )
        .await
        .unwrap()
        .iter()
        .map(|row| row.get(0))
        .collect()
}

/// [`FUNCTIONS`] as `name(arguments)`.
fn listed(list: &[(&str, &str, &str)]) -> BTreeSet<String> {
    list.iter()
        .map(|(name, args, _)| format!("{name}({args})"))
        .collect()
}

/// What the schema has and the list does not, and what the list names and the schema lacks.
fn differences(schema: &BTreeSet<String>, list: &BTreeSet<String>) -> (Vec<String>, Vec<String>) {
    (
        schema.difference(list).cloned().collect(),
        list.difference(schema).cloned().collect(),
    )
}

async fn drop_store(pool: &Pool, p: &str) {
    let client = pool.get().await.unwrap();
    for (name, args, _) in FUNCTIONS.iter().rev() {
        let _ = client
            .batch_execute(&format!("DROP FUNCTION IF EXISTS {p}{name}({args})"))
            .await;
    }
    for table in [
        "body",
        "run_blob",
        "blob",
        "push",
        "journal",
        "runs",
        "meta",
        "memory_lesson",
    ] {
        let _ = client
            .batch_execute(&format!("DROP TABLE IF EXISTS {p}{table} CASCADE"))
            .await;
    }
}

/// The decisive test of slice P0: a fresh database, migrated, holds exactly the listed functions,
/// and each one answers its call.
#[tokio::test]
async fn every_function_is_created_and_answers() {
    let Some(url) = support::test_url() else {
        return;
    };
    let pool = support::pool(&url, 2);
    let p = prefix("fn");
    let store = PgStore::from_pool(pool.clone())
        .with_table_prefix(&p)
        .unwrap();
    store.migrate().await.unwrap();

    let (unlisted, missing) =
        differences(&functions_in_schema(&pool, &p).await, &listed(FUNCTIONS));
    assert!(
        unlisted.is_empty(),
        "functions the schema has and FUNCTIONS does not list: {unlisted:?}"
    );
    assert!(
        missing.is_empty(),
        "functions FUNCTIONS lists and the schema lacks: {missing:?}"
    );
    let client = pool.get().await.unwrap();
    for (name, _, call) in FUNCTIONS {
        let call = call.replace("{p}", &p);
        client
            .batch_execute(&call)
            .await
            .unwrap_or_else(|e| panic!("{p}{name}: {call}: {e}"));
    }
    drop(client);
    drop_store(&pool, &p).await;
}

/// The comparison of the test above, broken on purpose both ways: a function the schema has that
/// the list does not name, and one the list names that the schema lacks, are each reported.
#[tokio::test]
async fn the_function_check_reports_an_unlisted_and_a_missing_function() {
    let Some(url) = support::test_url() else {
        return;
    };
    let pool = support::pool(&url, 2);
    let p = prefix("fncheck");
    let store = PgStore::from_pool(pool.clone())
        .with_table_prefix(&p)
        .unwrap();
    store.migrate().await.unwrap();
    support::exec(
        &pool,
        &format!("CREATE FUNCTION {p}stray(n integer) RETURNS integer LANGUAGE sql RETURN n"),
    )
    .await;

    let mut list: Vec<(&str, &str, &str)> = FUNCTIONS.to_vec();
    list.push(("ghost", "", "SELECT {p}ghost()"));
    let (unlisted, missing) = differences(&functions_in_schema(&pool, &p).await, &listed(&list));
    assert_eq!(unlisted, ["stray(n integer)"]);
    assert_eq!(missing, ["ghost()"]);

    support::exec(&pool, &format!("DROP FUNCTION {p}stray(integer)")).await;
    drop_store(&pool, &p).await;
}

/// A database of schema version 6 (the release before the functions) gets them on its next
/// start, and is stamped with the current version.
#[tokio::test]
async fn a_version_6_database_gets_the_functions() {
    let Some(url) = support::test_url() else {
        return;
    };
    let pool = support::pool(&url, 2);
    let p = prefix("fnup");
    let store = PgStore::from_pool(pool.clone())
        .with_table_prefix(&p)
        .unwrap();
    store.migrate().await.unwrap();
    // Back to version 6: no function, the version row at 6.
    let client = pool.get().await.unwrap();
    for (name, args, _) in FUNCTIONS.iter().rev() {
        client
            .batch_execute(&format!("DROP FUNCTION {p}{name}({args})"))
            .await
            .unwrap();
    }
    drop(client);
    support::exec(
        &pool,
        &format!("UPDATE {p}meta SET value = '6' WHERE key = 'schema_version'"),
    )
    .await;
    assert!(functions_in_schema(&pool, &p).await.is_empty());

    store.migrate().await.unwrap();
    let version: String = support::scalar(
        &pool,
        &format!("SELECT value FROM {p}meta WHERE key = 'schema_version'"),
        &[],
    )
    .await;
    assert_eq!(version, SCHEMA_VERSION.to_string());
    assert_eq!(
        functions_in_schema(&pool, &p).await,
        listed(FUNCTIONS),
        "the upgrade made exactly the listed functions"
    );
    drop_store(&pool, &p).await;
}

/// A database of schema version 8 (the release before the claim function) has the tables and no
/// function: its next start creates the function, stamps 9, and a claim through the store works.
#[tokio::test]
async fn a_version_8_database_gets_the_claim_function_and_claims() {
    use adam_core::{ClaimScope, NewRun};
    let Some(url) = support::test_url() else {
        return;
    };
    let pool = support::pool(&url, 2);
    let p = prefix("fn8");
    let store = PgStore::from_pool(pool.clone())
        .with_table_prefix(&p)
        .unwrap();
    store.migrate().await.unwrap();
    for (name, args, _) in FUNCTIONS.iter().rev() {
        support::exec(&pool, &format!("DROP FUNCTION {p}{name}({args})")).await;
    }
    support::exec(
        &pool,
        &format!("UPDATE {p}meta SET value = '8' WHERE key = 'schema_version'"),
    )
    .await;
    assert!(functions_in_schema(&pool, &p).await.is_empty());

    store.migrate().await.unwrap();
    assert_eq!(functions_in_schema(&pool, &p).await, listed(FUNCTIONS));
    let run = store
        .create_run(NewRun::new("claimer", serde_json::json!({"n": 1})))
        .await
        .unwrap();
    let at = adam_core::store::now() + jiff::SignedDuration::from_secs(1);
    let claimed = store
        .claim_due(
            &["claimer".to_owned()],
            "w",
            ClaimScope::Any,
            &[],
            at,
            std::time::Duration::from_secs(30),
            5,
        )
        .await
        .unwrap();
    assert_eq!(claimed.len(), 1);
    assert_eq!(claimed[0].run.id, run.id);
    assert_eq!(claimed[0].run.state, serde_json::json!({"n": 1}));
    drop_store(&pool, &p).await;
}

/// A real server older than 18 is refused with `Invalid` before any DDL, and holds no object of
/// the prefix afterwards. CI runs no such server (every job runs 18), so this runs only where
/// `ADAM_TEST_POSTGRES_BELOW_FLOOR_URL` names one, and skips otherwise, even under
/// `ADAM_TEST_REQUIRE_DB=1`; the floor-raised test in the crate's unit tests is the one CI runs.
#[tokio::test]
async fn a_server_below_18_is_refused_before_any_ddl() {
    let Ok(url) = std::env::var("ADAM_TEST_POSTGRES_BELOW_FLOOR_URL") else {
        return;
    };
    let pool = support::pool(&url, 2);
    let version: i32 = support::scalar(
        &pool,
        "SELECT current_setting('server_version_num')::integer",
        &[],
    )
    .await;
    assert!(
        version < MIN_SERVER_VERSION_NUM,
        "ADAM_TEST_POSTGRES_BELOW_FLOOR_URL names a {version} server, not one below the floor"
    );
    let p = prefix("old");
    let store = PgStore::from_pool(pool.clone())
        .with_table_prefix(&p)
        .unwrap();
    let err = store.migrate().await.unwrap_err();
    assert_eq!(err.class(), ErrorClass::Invalid, "{err:?}");
    assert!(err.to_string().contains("is older than 18"), "{err}");
    let objects: i64 = support::scalar(
        &pool,
        "SELECT (SELECT count(*) FROM pg_class WHERE starts_with(relname::text, $1))
              + (SELECT count(*) FROM pg_proc WHERE starts_with(proname::text, $1))",
        &[&p],
    )
    .await;
    assert_eq!(objects, 0, "the refused migration created something");
}

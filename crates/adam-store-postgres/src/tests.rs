//! The unit tests of this crate.

use super::*;
use adam_error::Classify;

#[test]
fn the_defaults_are_sixteen_connections_and_no_timeout() {
    assert_eq!(MIN_POOL_SIZE, 2);
    assert_eq!(DEFAULT_POOL_SIZE, 16);
    let pg = PgConfig::parse("postgres://u@h/d").expect("a URL");
    let store = PgStore::from_config(pg, 16).expect("a lazy store");
    assert_eq!(store.pool().status().max_size, 16);
    assert_eq!(store.statement_timeout_ms, 0);
}

#[test]
fn settings_are_validated_before_a_pool_is_built() {
    let pg = PgConfig::parse("postgres://u@h/d").expect("a URL");
    let bad = PoolSettings {
        min_connections: 40,
        ..PoolSettings::default()
    };
    let err = PgStore::from_settings(pg.clone(), None, &bad).unwrap_err();
    assert!(matches!(err, StoreError::InvalidInput(_)), "{err:?}");
    assert!(err.to_string().contains("database.pool.minConnections"));
    let ok = PoolSettings {
        max_connections: 5,
        statement_timeout_ms: 1500,
        ..PoolSettings::default()
    };
    let store = PgStore::from_settings(pg, None, &ok).expect("a store");
    assert_eq!(store.pool().status().max_size, 5);
    assert_eq!(store.statement_timeout_ms, 1500);
}

/// The timeout is `SET LOCAL` in a transaction of the store's own, so a statement past it is
/// cancelled as a transient error, the connection stays usable, and nothing is left on the
/// session or sent as a start-up option.
#[tokio::test]
async fn the_statement_timeout_is_set_per_transaction_and_leaves_no_session_state() {
    let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
        return;
    };
    let settings = PoolSettings {
        max_connections: 2,
        statement_timeout_ms: 200,
        ..PoolSettings::default()
    };
    let store = PgStore::from_settings(PgConfig::parse(&url).unwrap(), None, &settings).unwrap();
    let mut conn = store.conn().await.unwrap();
    let sleep = conn.prepare_cached("SELECT pg_sleep(5)").await.unwrap();
    let err = classify(conn.query_one(&sleep, &[]).await.unwrap_err());
    assert_eq!(err.class(), ErrorClass::Transient, "{err:?}");
    let show = conn.prepare_cached("SHOW statement_timeout").await.unwrap();
    // Inside the store's transaction the bound is set; outside it the session has none.
    let inside: String = decode_at(&conn.query_one(&show, &[]).await.unwrap(), 0).unwrap();
    assert_eq!(inside, "200ms");
    let outside: String = decode_at(&conn.object.query_one(&show, &[]).await.unwrap(), 0).unwrap();
    assert_ne!(
        outside, "200ms",
        "SET LOCAL must not outlive its transaction"
    );
    drop(conn);
    let startup: String = {
        let c = store.pool().get().await.unwrap();
        let row = c.query_one("SHOW statement_timeout", &[]).await.unwrap();
        decode_at(&row, 0).unwrap()
    };
    assert_ne!(startup, "200ms", "no start-up option is sent");
}

/// The migration takes its session lock on the direct URL: with a pooled URL that nothing
/// answers, `migrate` still succeeds, so it never touched the pool.
#[tokio::test]
async fn migrate_uses_the_direct_url_not_the_pool() {
    let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
        return;
    };
    let unreachable = PgConfig::parse("postgres://u@127.0.0.1:1/none").unwrap();
    let direct = PgConfig::parse(&url).unwrap();
    let store = PgStore::from_settings(unreachable, Some(direct), &PoolSettings::default())
        .unwrap()
        .with_table_prefix("pooltest_direct_")
        .unwrap();
    store.migrate().await.expect("migrated through directUrl");
}

#[test]
fn the_store_keeps_blobs_and_bodies() {
    let pg = PgConfig::parse("postgres://u@h/d").expect("a URL");
    let store = PgStore::from_pool(pg.pool(1).expect("a lazy pool"));
    assert!(Store::keeps_blobs(&store));
    assert!(Store::keeps_bodies(&store));
}

#[tokio::test]
async fn a_pool_size_out_of_range_is_refused_before_connecting() {
    // No server is needed: the size is checked before a connection is attempted.
    for size in [0, 1, MAX_POOL_SIZE + 1] {
        let err = PgStore::connect_with_pool_size("postgres://example.invalid/db", size)
            .await
            .unwrap_err();
        assert!(
            matches!(err, StoreError::InvalidInput(_)),
            "{size}: {err:?}"
        );
    }
}

/// The live statements are the checked-in schema fixture, whitespace-normalised, so a change
/// to `Sql::new` cannot silently stop being the schema a database already has.
/// `ADAM_WRITE_FIXTURE=1` rewrites the fixture instead of comparing (the migration is the
/// source of truth; the fixture is what a database built by this release already has).
/// `tests/fixtures/schema-v5.sql` stays: it is the pre-#361 schema the upgrade test applies.
///
/// The fixture is named for its version, so a change to the statements, a function's included,
/// that does not bump [`SCHEMA_VERSION`] shows in review as an edit of a released version's
/// fixture: a start on a current schema runs no DDL, so such a change would never reach a
/// database (ADR 0082, decision 10).
#[test]
fn the_statements_equal_the_version_17_fixture() {
    assert_eq!(
        SCHEMA_VERSION, 17,
        "a new version gets a fixture of its own"
    );
    let sql = Sql::new("adam_");
    assert!(
        sql.migrate.len() > 4,
        "the fixture must hold the whole migration"
    );
    let mut generated = String::from(
        "-- The schema version 17 that adam-store-postgres emits.\n\
             -- Regenerate with ADAM_WRITE_FIXTURE=1 cargo test -p adam-store-postgres --lib the_statements_equal_the_version_17_fixture\n",
    );
    generated.push_str(&sql.migrate.join(";\n\n"));
    generated.push_str(";\n");
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/schema-v17.sql");
    if std::env::var_os("ADAM_WRITE_FIXTURE").is_some() {
        std::fs::write(path, &generated).expect("write the fixture");
    }
    let fixture = include_str!("../tests/fixtures/schema-v17.sql");
    assert_eq!(
        normalise(&(sql.migrate.join("; ") + ";")),
        normalise(fixture)
    );
}

/// ADR 0082, decision 11: 18.0 and later pass, anything older is `Invalid` (exit 78).
#[test]
fn the_floor_is_postgresql_18() {
    assert_eq!(MIN_SERVER_VERSION_NUM, 180_000);
    for ok in [180_000, 180_007, 190_000, 200_001] {
        check_server_version(ok, MIN_SERVER_VERSION_NUM).unwrap_or_else(|e| panic!("{ok}: {e}"));
    }
    for old in [179_999, 170_006, 160_013, 120_022] {
        let err = check_server_version(old, MIN_SERVER_VERSION_NUM).unwrap_err();
        assert!(matches!(err, StoreError::InvalidInput(_)), "{old}: {err:?}");
        assert_eq!(err.class(), ErrorClass::Invalid, "{old}");
    }
    let message = check_server_version(170_006, MIN_SERVER_VERSION_NUM)
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("PostgreSQL 17.6 is older than 18"),
        "{message}"
    );
    assert!(message.contains("nothing was changed"), "{message}");
}

/// The store's half of ADR 0082 decision 4: each `AD` code becomes the variant of its row, and
/// that variant's class is the class `adam_postgres::AdamSqlState` gives the code.
#[test]
fn each_refusal_is_the_variant_of_its_code_with_its_class() {
    let run = RunId(Uuid::new_v4());
    let call = Call {
        run,
        expected: 4,
        step: Some((7, "fetch")),
    };
    for state in AdamSqlState::ALL {
        let built = refusal(state, "the message", Some("search"), call).expect("built");
        assert_eq!(built.class(), state.class(), "{state}");
        match (state, built) {
            (AdamSqlState::InvalidInput, StoreError::InvalidInput(m))
            | (AdamSqlState::Corrupt, StoreError::Corrupt(m)) => assert_eq!(m, "the message"),
            (
                AdamSqlState::NonDeterminism,
                StoreError::NonDeterminism {
                    run: r,
                    seq,
                    recorded,
                    requested,
                },
            ) => {
                assert_eq!((r, seq), (run, 7));
                assert_eq!(recorded, "search", "the recorded name is the DETAIL");
                assert_eq!(requested, "fetch");
            }
            (
                AdamSqlState::Conflict,
                StoreError::Conflict {
                    run: r,
                    expected,
                    actual,
                },
            ) => assert_eq!((r, expected, actual), (run, 4, 4)),
            (state, other) => panic!("{state} became {other:?}"),
        }
    }
    // A non-determinism the call cannot describe is left to `classify`, which gives it the
    // table's class.
    let no_step = Call { step: None, ..call };
    assert!(refusal(AdamSqlState::NonDeterminism, "m", None, no_step).is_none());
}

/// Whitespace runs collapse to one space; comment lines are dropped.
fn normalise(sql: &str) -> String {
    let without_comments = sql
        .lines()
        .filter(|line| !line.trim_start().starts_with("--"))
        .collect::<Vec<_>>()
        .join("\n");
    without_comments
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

#[tokio::test]
async fn sqlstates_are_classified_against_a_real_server() {
    let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
        return;
    };
    let config = PgConfig::parse(&url).expect("url");
    let pool = config.pool(1).expect("pool");
    let client = pool.get().await.expect("connect");
    for (state, want) in [
        ("40001", ErrorClass::Transient), // serialization failure
        ("40P01", ErrorClass::Transient), // deadlock
        ("08006", ErrorClass::Transient), // connection failure
        ("53300", ErrorClass::Transient), // too many connections
        ("57P01", ErrorClass::Transient), // admin shutdown
        ("42601", ErrorClass::Internal),  // syntax error
        ("23514", ErrorClass::Internal),  // check violation
        ("AD001", ErrorClass::Invalid),   // adam's own (ADR 0082 decision 4)
        ("AD002", ErrorClass::Corrupt),
        ("AD003", ErrorClass::Corrupt),
        ("AD004", ErrorClass::Conflict),
        ("AD005", ErrorClass::Internal), // an `AD` code this release does not know
    ] {
        let stmt = format!("DO $$ BEGIN RAISE EXCEPTION 'boom' USING ERRCODE = '{state}'; END $$");
        let err = client.batch_execute(&stmt).await.expect_err("it raises");
        assert_eq!(classify(err).class(), want, "SQLSTATE {state}");
    }
    // A real syntax error on a raw query, not a raised one.
    let err = client
        .batch_execute("SELEC 1")
        .await
        .expect_err("syntax error");
    assert_eq!(classify(err).class(), ErrorClass::Internal);

    // The store builds each `AD` code's variant from what the server sent: the message, and
    // for a non-determinism the recorded step's name in `DETAIL`.
    let run = RunId(Uuid::new_v4());
    let call = Call {
        run,
        expected: 3,
        step: Some((5, "fetch")),
    };
    for state in AdamSqlState::ALL {
        let stmt = format!(
            "DO $$ BEGIN RAISE EXCEPTION 'refused by the database' \
                 USING ERRCODE = '{state}', DETAIL = 'search'; END $$"
        );
        let err = client.batch_execute(&stmt).await.expect_err("it raises");
        let built = refused(err, call).expect("one of adam's codes");
        assert_eq!(built.class(), state.class(), "{state}");
        match built {
            StoreError::InvalidInput(m) | StoreError::Corrupt(m) => {
                assert_eq!(m, "refused by the database", "{state}");
            }
            StoreError::NonDeterminism { recorded, .. } => assert_eq!(recorded, "search"),
            StoreError::Conflict { run: r, .. } => assert_eq!(r, run),
            other => panic!("{state} became {other:?}"),
        }
    }
    // PostgreSQL's own codes come back to the caller's mapping untouched.
    let err = client
        .batch_execute("DO $$ BEGIN RAISE EXCEPTION 'x' USING ERRCODE = '23505'; END $$")
        .await
        .expect_err("it raises");
    let back = refused(err, call).expect_err("not one of adam's");
    assert_eq!(back.code().map(|c| c.code()), Some("23505"));
}

/// ADR 0082, decision 11, on the one server CI runs: with the floor raised above the server's
/// own version the migration is refused as an older server is, `Invalid`, and the database
/// holds no object of the prefix afterwards (no table, no index, no function). The real thing,
/// an older server, is `tests/functions.rs`'s `a_server_below_18_is_refused_before_any_ddl`.
#[tokio::test]
async fn a_server_below_the_floor_is_refused_before_any_ddl() {
    let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
        return;
    };
    let pool = PgConfig::parse(&url).expect("url").pool(2).expect("pool");
    let p = format!("adam_floor_{}_", &Uuid::new_v4().simple().to_string()[..12]);
    let store = PgStore::from_pool(pool.clone())
        .with_table_prefix(&p)
        .unwrap();
    let client = pool.get().await.unwrap();
    let actual: i32 = client
        .query_one("SELECT current_setting('server_version_num')::integer", &[])
        .await
        .unwrap()
        .get(0);
    let err = store.migrate_with_floor(actual + 1).await.unwrap_err();
    assert!(matches!(err, StoreError::InvalidInput(_)), "{err:?}");
    assert_eq!(err.class(), ErrorClass::Invalid);
    let objects: i64 = client
        .query_one(
            "SELECT (SELECT count(*) FROM pg_class WHERE starts_with(relname::text, $1))
                      + (SELECT count(*) FROM pg_proc WHERE starts_with(proname::text, $1))",
            &[&p],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(objects, 0, "a refused migration created something");
    // The same store on the real floor migrates: the refusal was the floor and nothing else.
    store.migrate().await.unwrap();
    for table in [
        "body", "run_blob", "blob", "push", "journal", "runs", "meta",
    ] {
        let _ = client
            .batch_execute(&format!("DROP TABLE IF EXISTS {p}{table} CASCADE"))
            .await;
    }
}

/// The version 3 -> 4 listing index is rebuilt without taking `runs` from live traffic: a
/// concurrent build and drop take `SHARE UPDATE EXCLUSIVE`, which a writer's `ROW EXCLUSIVE`
/// does not conflict with, so a write beside them completes. The non-concurrent pair took
/// `ACCESS EXCLUSIVE` for the drop and `SHARE` for the build, and every write queued behind
/// the whole build.
#[tokio::test]
async fn the_listing_index_upgrade_does_not_wait_for_live_traffic() {
    let Some(url) = adam_core::testing::test_env("ADAM_TEST_POSTGRES_URL") else {
        return;
    };
    let config = PgConfig::parse(&url).expect("url");
    let pool = config.pool(4).expect("pool");
    let p = format!(
        "adam_online_{}_",
        &Uuid::new_v4().simple().to_string()[..12]
    );
    let store = PgStore::from_pool(pool.clone())
        .with_table_prefix(&p)
        .unwrap();
    store.migrate().await.unwrap();
    // Put the database back at version 3: the old index, and no new one.
    for stmt in [
        format!("DROP INDEX {p}runs_list_status"),
        format!(
            "CREATE INDEX {p}runs_list ON {p}runs (agent, (conversation_id COLLATE \"C\"),
                                                        updated_at DESC, id DESC)
                 WHERE conversation_id IS NOT NULL"
        ),
        format!("UPDATE {p}meta SET value = '3' WHERE key = 'schema_version'"),
    ] {
        pool.get()
            .await
            .unwrap()
            .batch_execute(&stmt)
            .await
            .unwrap();
    }

    // A writer holds its table lock open. A concurrent build runs beside it; a non-concurrent
    // one queues for `ACCESS EXCLUSIVE`/`SHARE` and a write queues behind it.
    let mut writer = pool.get().await.unwrap();
    let tx = writer.transaction().await.unwrap();
    tx.batch_execute(&format!("LOCK TABLE {p}runs IN ROW EXCLUSIVE MODE"))
        .await
        .unwrap();

    let upgrade = {
        let store = store.clone();
        let pool = pool.clone();
        tokio::spawn(async move {
            let mut client = Object::take(pool.get().await.expect("a connection"));
            store.upgrade_listing_index(&mut client).await
        })
    };
    // Wait until the build holds its `SHARE UPDATE EXCLUSIVE` lock on `runs`: from then on the
    // probe below runs beside the DDL itself, not before or after it. (A non-concurrent build
    // asks for `SHARE`/`ACCESS EXCLUSIVE` instead, so this wait times out and the test fails.)
    let build_started = async {
        loop {
            let client = pool.get().await.unwrap();
            let held: i64 = client
                .query_one(
                    "SELECT count(*) FROM pg_locks
                          WHERE locktype = 'relation' AND relation = to_regclass($1)
                            AND mode = 'ShareUpdateExclusiveLock' AND granted",
                    &[&format!("{p}runs")],
                )
                .await
                .unwrap()
                .get(0);
            if held > 0 {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(5), build_started)
        .await
        .expect("the upgrade never took its ShareUpdateExclusiveLock on runs");
    let probe = Uuid::new_v4();
    let client = pool.get().await.unwrap();
    tokio::time::timeout(
        Duration::from_secs(2),
        client.batch_execute(&format!(
            "INSERT INTO {p}runs (id, agent, status, state, version, created_at, updated_at)
                 VALUES ('{probe}', 'probe', 'runnable', '{{}}'::jsonb, 1, now(), now())"
        )),
    )
    .await
    .expect("a write waited for the listing-index upgrade")
    .expect("the write");
    assert!(
        !upgrade.is_finished(),
        "the upgrade finished before the probe, so the probe proved nothing"
    );

    // The build waits for the writer's transaction to end, not the other way round.
    tx.rollback().await.unwrap();
    upgrade.await.unwrap().expect("the listing index upgrade");
    let client = pool.get().await.unwrap();
    let written: i64 = client
        .query_one(
            &format!("SELECT count(*) FROM {p}runs WHERE id = $1"),
            &[&probe],
        )
        .await
        .unwrap()
        .get(0);
    assert_eq!(written, 1, "the write landed beside the build");

    let valid: Option<bool> = client
        .query_opt(
            "SELECT indisvalid FROM pg_index WHERE indexrelid = to_regclass($1)",
            &[&format!("{p}runs_list_status")],
        )
        .await
        .unwrap()
        .map(|row| row.get(0));
    assert_eq!(valid, Some(true), "the new index is valid");
    let old: Option<String> = client
        .query_opt(
            "SELECT indexdef FROM pg_indexes
                  WHERE schemaname = current_schema() AND indexname = $1",
            &[&format!("{p}runs_list")],
        )
        .await
        .unwrap()
        .map(|row| row.get(0));
    assert_eq!(old, None, "the version 3 index was dropped");

    for table in ["push", "journal", "runs", "meta"] {
        let _ = client
            .batch_execute(&format!("DROP TABLE IF EXISTS {p}{table} CASCADE"))
            .await;
    }
}

/// `activity` is gated at one statement (ADR 0095, T4, `tests/budgets.toml`). It reads the busy
/// runs, the next due time and the epoch counts of ANR-1575 from one function, which passes over
/// the open runs once: a second pass turned the latency budget red on the deep run (#1056).
#[test]
fn activity_is_one_statement_that_reads_the_runs_once() {
    let sql = Sql::new("adam_");
    let statement: &str = &sql.activity;
    assert_eq!(statement.matches("adam_activity").count(), 1, "{statement}");
    assert!(statement.contains("adam_activity_by_epoch("), "{statement}");
    assert!(
        !statement.contains(';'),
        "one statement, not a batch: {statement}"
    );
}

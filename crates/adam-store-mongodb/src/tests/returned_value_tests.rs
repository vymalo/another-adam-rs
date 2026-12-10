//! The values the store returns.

use super::*;
use serde_json::json;

async fn store() -> Option<MongoStore> {
    let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
    let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let store = MongoStore::connect(&uri, &db).await.expect("connect");
    store.migrate().await.expect("migrate");
    Some(store)
}

fn agent() -> String {
    format!("returned-{}", Uuid::now_v7().simple())
}

#[tokio::test(flavor = "current_thread")]
async fn a_write_returns_the_cleaned_value_it_stored() {
    let Some(store) = store().await else { return };
    let agent = agent();

    let created = store
        .create_run(NewRun::new(
            &agent,
            json!({"nested": {"k\u{0}ey": ["a\u{0}b", {"deep": [1, 2, {"text": "x\u{0}y"}]}]}}),
        ))
        .await
        .unwrap();
    let want = json!({
        "nested": {"k\u{FFFD}ey": ["a\u{FFFD}b", {"deep": [1, 2, {"text": "x\u{FFFD}y"}]}]},
    });
    assert!(created.state.is_null(), "a write does not echo the state");
    assert_eq!(
        store.load_run(created.id).await.unwrap().unwrap().state,
        want,
        "the stored state is the cleaned one"
    );

    let committed = store
        .commit_run(
            created.id,
            created.version,
            RunUpdate::new(
                RunStatus::Parked,
                json!({"turn": 2, "log": ["ok", "bad\u{0}byte"]}),
            ),
        )
        .await
        .unwrap();
    assert!(committed.state.is_null());
    let stored = store.load_run(created.id).await.unwrap().unwrap();
    assert_eq!(
        stored.state,
        json!({"turn": 2, "log": ["ok", "bad\u{FFFD}byte"]})
    );
    assert_eq!(
        stored,
        RunRecord {
            state: stored.state.clone(),
            ..committed
        },
        "every other field of the returned record is the stored one"
    );

    let entry = store
        .journal_put(
            created.id,
            JournalEntry::ok(
                0,
                "tool",
                json!({"out": "a\u{0}b", "nested": {"k\u{0}ey": [1, {"x": "y"}]}}),
            ),
        )
        .await
        .unwrap();
    assert_eq!(
        entry.payload,
        json!({"out": "a\u{FFFD}b", "nested": {"k\u{FFFD}ey": [1, {"x": "y"}]}}),
        "a journal entry returns the payload it stored"
    );
    assert_eq!(
        entry,
        store.journal_get(created.id, 0).await.unwrap().unwrap(),
        "the returned entry is the stored one"
    );
}

#[tokio::test(flavor = "current_thread")]
async fn a_write_returns_a_large_value_without_converting_it_back() {
    let Some(store) = store().await else { return };
    let agent = agent();

    let big = json!({"blob": "x".repeat(1024 * 1024), "nested": {"turn": 1}});
    let before = conversion_counter::calls();
    let created = store
        .create_run(NewRun::new(&agent, big.clone()))
        .await
        .unwrap();
    assert_eq!(
        conversion_counter::calls() - before,
        0,
        "create_run converts nothing back"
    );
    assert!(created.state.is_null(), "a write does not echo the state");
    assert_eq!(
        store.load_run(created.id).await.unwrap().unwrap().state,
        big
    );

    // A read does convert, so a counter that never moved would fail here.
    let before = conversion_counter::calls();
    let loaded = store.load_run(created.id).await.unwrap().unwrap();
    assert_eq!(
        conversion_counter::calls() - before,
        1,
        "load_run converts the stored state once"
    );
    assert_eq!(loaded.state, big);

    let next = json!({"blob": "y".repeat(1024 * 1024), "nested": {"turn": 2}});
    let before = conversion_counter::calls();
    let committed = store
        .commit_run(
            created.id,
            created.version,
            RunUpdate::new(RunStatus::Runnable, next.clone()),
        )
        .await
        .unwrap();
    // The projected pre-read leaves the old state out and the record it returns adds none.
    assert_eq!(
        conversion_counter::calls() - before,
        0,
        "commit_run converts neither the old state nor the new one"
    );
    assert!(committed.state.is_null());
    let stored = store.load_run(created.id).await.unwrap().unwrap();
    assert_eq!(stored.state, next);
    assert_eq!(
        stored,
        RunRecord {
            state: stored.state.clone(),
            ..committed
        }
    );

    let payload = json!({"content": "z".repeat(1024 * 1024)});
    let before = conversion_counter::calls();
    let entry = store
        .journal_put(created.id, JournalEntry::ok(0, "tool", payload.clone()))
        .await
        .unwrap();
    assert_eq!(
        conversion_counter::calls() - before,
        0,
        "journal_put converts nothing back"
    );
    assert_eq!(entry.payload, payload);

    let before = conversion_counter::calls();
    let got = store.journal_get(created.id, 0).await.unwrap().unwrap();
    assert_eq!(
        conversion_counter::calls() - before,
        1,
        "journal_get converts the stored payload once"
    );
    assert_eq!(got, entry);
}

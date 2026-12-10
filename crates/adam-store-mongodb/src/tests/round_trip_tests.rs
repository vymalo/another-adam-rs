//! Record and document round trips.

use std::sync::Arc;

use mongodb::event::EventHandler;
use mongodb::event::command::CommandEvent;
use mongodb::options::ClientOptions;
use serde_json::json;

use super::*;

/// A store whose client reports every command it starts, so a test can count the round trips
/// of one operation. The callback runs on the operation's own task, so nothing races.
async fn counted() -> Option<(MongoStore, Arc<adam_cell::Cell<Vec<String>>>)> {
    let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
    let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let seen = Arc::new(adam_cell::Cell::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let mut options = ClientOptions::parse(&uri).await.expect("options");
    options.command_event_handler = Some(EventHandler::callback(move |event: CommandEvent| {
        if let CommandEvent::Started(event) = event {
            sink.with(|state| state.push(event.command_name));
        }
    }));
    let client = Client::with_options(options).expect("client");
    Some((MongoStore::new(client.database(&db)), seen))
}

/// The commands a store operation sent since the last call, ignoring the driver's own
/// handshakes.
fn sent(seen: &Arc<adam_cell::Cell<Vec<String>>>) -> Vec<String> {
    seen.with(|names| {
        let taken = names.clone();
        names.clear();
        taken
            .into_iter()
            .filter(|name| {
                !matches!(
                    name.as_str(),
                    "hello" | "isMaster" | "ismaster" | "ping" | "endSessions"
                )
            })
            .collect()
    })
}

/// A journaled step is `journal_get` (one read) plus `journal_put`. `journal_put` used to cost
/// four round trips (read, run check, insert, run check); an upsert that returns the winner
/// costs one write. The run is checked before the write, so a call for a run that is gone
/// writes nothing, and once more after a first write, so a write that raced a purge removes
/// itself (#753). A replay is the check before and the upsert: it wrote nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_journal_entry_is_one_write_and_the_checks_around_it() {
    let Some((store, seen)) = counted().await else {
        return;
    };
    store.migrate().await.expect("migrate");
    let run = store
        .create_run(NewRun::new("round-trip", json!({})))
        .await
        .expect("create");
    sent(&seen);

    let entry = store
        .journal_put(run.id, JournalEntry::ok(0, "tool", json!({"x": 1})))
        .await
        .expect("put");
    assert_eq!(entry.payload, json!({"x": 1}));
    let commands = sent(&seen);
    assert_eq!(
        commands,
        vec!["find", "findAndModify", "find"],
        "the check that the run lives, the upsert, and the check that it still lives"
    );

    // A replay writes nothing new: the winner's document comes back in the same round trip.
    let again = store
        .journal_put(run.id, JournalEntry::ok(0, "tool", json!({"x": 2})))
        .await
        .expect("put");
    assert_eq!(again.payload, json!({"x": 1}), "the first writer wins");
    let commands = sent(&seen);
    assert_eq!(
        commands,
        vec!["find", "findAndModify"],
        "a replay is the check and the one upsert: the winner comes back with it"
    );
    assert_eq!(
        store.journal_get(run.id, 0).await.unwrap().unwrap(),
        entry,
        "the stored entry is the first one"
    );
}

/// G1: a claim is one `findAndModify` per run it leases, and one more only when it asked for
/// more than was due. There is no read of candidates and no read-back.
#[tokio::test(flavor = "current_thread")]
async fn a_claim_is_one_command_per_run() {
    let Some((store, seen)) = counted().await else {
        return;
    };
    store.migrate().await.expect("migrate");
    let agent = format!("claim-{}", Uuid::now_v7());
    for _ in 0..2 {
        store
            .create_run(NewRun::new(&agent, json!({})))
            .await
            .expect("create");
    }
    sent(&seen);
    let ttl = Duration::from_secs(30);
    let one = store
        .claim_due(
            std::slice::from_ref(&agent),
            "w",
            ClaimScope::Any,
            &[],
            now(),
            ttl,
            1,
        )
        .await
        .expect("claim");
    assert_eq!(one.len(), 1);
    assert_eq!(sent(&seen), vec!["findAndModify"]);
    let rest = store
        .claim_due(
            std::slice::from_ref(&agent),
            "w",
            ClaimScope::Pinned,
            &[],
            now(),
            ttl,
            5,
        )
        .await
        .expect("claim");
    assert_eq!(rest.len(), 1);
    assert_eq!(
        sent(&seen),
        vec!["findAndModify", "findAndModify"],
        "the second run, then the one that finds nothing"
    );
}

/// G1: the activity is one aggregation, not a count and a find.
#[tokio::test(flavor = "current_thread")]
async fn the_activity_is_one_aggregation() {
    let Some((store, seen)) = counted().await else {
        return;
    };
    store.migrate().await.expect("migrate");
    let agent = format!("activity-{}", Uuid::now_v7());
    store
        .create_run(NewRun::new(&agent, json!({})))
        .await
        .expect("create");
    sent(&seen);
    let activity = store
        .activity(std::slice::from_ref(&agent), now())
        .await
        .expect("activity");
    assert_eq!(activity.busy, 0);
    assert!(activity.next_due_at.is_some());
    assert_eq!(sent(&seen), vec!["aggregate"]);
}

/// G1: putting a push configuration is one upsert and the check that its run still lives.
#[tokio::test(flavor = "current_thread")]
async fn a_push_configuration_is_one_upsert_and_one_check() {
    let Some((store, seen)) = counted().await else {
        return;
    };
    store.migrate().await.expect("migrate");
    let run = store
        .create_run(NewRun::new("push-trip", json!({})))
        .await
        .expect("create");
    sent(&seen);
    let config = NewPushConfig {
        run: run.id,
        id: "cfg".to_owned(),
        agent: "push-trip".to_owned(),
        owner: "me".to_owned(),
        config: json!({"url": "x"}),
        cursor: json!(null),
    };
    let first = store.push_put(config.clone()).await.expect("put");
    assert_eq!(first.version, 1);
    assert_eq!(sent(&seen), vec!["findAndModify", "find"]);
    let second = store.push_put(config).await.expect("put again");
    assert_eq!(
        second.version, 2,
        "a replaced configuration moves its version"
    );
    assert_eq!(sent(&seen), vec!["findAndModify", "find"]);
}

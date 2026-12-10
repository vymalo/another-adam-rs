//! The blob sweep.

use std::sync::Arc;

use mongodb::event::EventHandler;
use mongodb::event::command::CommandEvent;
use mongodb::options::ClientOptions;
use serde_json::json;

use super::*;

/// A store over its own collections whose client records every command it starts.
async fn recorded() -> Option<(MongoStore, String, Arc<adam_cell::Cell<Vec<Document>>>)> {
    let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
    let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let prefix = format!("sweep_{}_", &Uuid::new_v4().simple().to_string()[..12]);
    let seen: Arc<adam_cell::Cell<Vec<Document>>> = Arc::default();
    let recorder = seen.clone();
    let mut options = ClientOptions::parse(&uri).await.expect("options");
    options.command_event_handler = Some(EventHandler::callback(move |event| {
        if let CommandEvent::Started(started) = event {
            recorder.with(|state| state.push(started.command));
        }
    }));
    let client = Client::with_options(options).expect("client");
    let store = MongoStore::new(client.database(&db))
        .with_collection_prefix(&prefix)
        .expect("prefix");
    store.migrate().await.expect("migrate");
    Some((store, prefix, seen))
}

async fn clean(store: &MongoStore, prefix: &str) {
    for name in [
        "runs", "journal", "push", "blob", "run_blob", "body", "meta",
    ] {
        let _ = store
            .database()
            .collection::<Document>(&format!("{prefix}{name}"))
            .drop()
            .await;
    }
}

fn digest(n: u32) -> BlobId {
    BlobId::from_hex(&format!("{n:064x}")).expect("a digest")
}

fn later() -> Timestamp {
    now() + SignedDuration::from_secs(3600)
}

async fn marked(store: &MongoStore) -> u64 {
    store
        .blobs
        .count_documents(doc! { BLOB_MARK: { "$exists": true } })
        .await
        .expect("count")
}

/// The point of the marker: a sweep reads the blobs that may be orphans, not every blob. After
/// one sweep has cleared the referenced blobs the next reads nothing (one `find`, no reference
/// check, no write), however many blobs are stored; releasing the references (a purge) makes
/// exactly those blobs candidates again.
#[tokio::test(flavor = "current_thread")]
async fn a_sweep_reads_only_the_candidates() {
    let Some((store, prefix, seen)) = recorded().await else {
        return;
    };
    let blobs: Vec<BlobId> = (0..40).map(digest).collect();
    for blob in &blobs {
        store.put_blob(blob, b"bytes").await.expect("put");
    }
    assert_eq!(marked(&store).await, 40, "a stored blob is a candidate");
    let run = store
        .create_run(NewRun::new("sweep-agent", json!({})))
        .await
        .expect("create");
    store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Done, json!({})).blobs(blobs[..30].to_vec()),
        )
        .await
        .expect("commit");

    assert_eq!(
        store.purge_blobs(later()).await.expect("sweep"),
        10,
        "the ten blobs no run names went"
    );
    assert_eq!(marked(&store).await, 0, "the referenced blobs are cleared");
    assert_eq!(store.blobs.count_documents(doc! {}).await.expect("n"), 30);

    seen.with(|state| state.clear());
    assert_eq!(store.purge_blobs(later()).await.expect("sweep"), 0);
    let commands = seen.with(std::mem::take);
    let names: Vec<&str> = commands
        .iter()
        .filter_map(|command| command.keys().next().map(String::as_str))
        .filter(|name| !matches!(*name, "hello" | "isMaster" | "ismaster" | "ping"))
        .collect();
    assert_eq!(
        names,
        vec!["find"],
        "a sweep with no candidate is one read of the candidates: no reference check, no write"
    );
    assert!(
        commands.iter().any(|command| command.contains_key("hint")),
        "the candidates are read through their own index"
    );

    // Releasing the references makes their blobs candidates, and only them.
    assert_eq!(
        store
            .purge_finished("sweep-agent", later())
            .await
            .expect("purge"),
        1
    );
    assert_eq!(store.blobs.count_documents(doc! {}).await.expect("n"), 0);
    clean(&store, &prefix).await;
}

/// A blob a surviving run still names is never deleted, however it is marked: another run's
/// reference keeps it when one run is purged.
#[tokio::test(flavor = "current_thread")]
async fn a_shared_blob_survives_the_purge_of_one_run() {
    let Some((store, prefix, _)) = recorded().await else {
        return;
    };
    let (shared, own) = (digest(1), digest(2));
    for blob in [&shared, &own] {
        store.put_blob(blob, b"bytes").await.expect("put");
    }
    let finished = store
        .create_run(NewRun::new("sweep-finished", json!({})))
        .await
        .expect("create");
    store
        .commit_run(
            finished.id,
            finished.version,
            RunUpdate::new(RunStatus::Done, json!({})).blobs(vec![shared.clone(), own.clone()]),
        )
        .await
        .expect("commit");
    let live = store
        .create_run(NewRun::new("sweep-live", json!({})))
        .await
        .expect("create");
    store
        .commit_run(
            live.id,
            live.version,
            RunUpdate::new(RunStatus::Runnable, json!({})).blobs(vec![shared.clone()]),
        )
        .await
        .expect("commit");
    assert_eq!(store.purge_blobs(later()).await.expect("sweep"), 0);

    assert_eq!(
        store
            .purge_finished("sweep-finished", later())
            .await
            .expect("purge"),
        1
    );
    assert!(store.blob_stored(&shared).await.expect("stored"));
    assert!(!store.blob_stored(&own).await.expect("stored"));
    // The shared blob is a candidate again (its reference went) and the sweep cleared it
    // once more because the live run names it.
    assert_eq!(marked(&store).await, 0);
    clean(&store, &prefix).await;
}

/// A blob stored by version 5 has no marker; `migrate` marks it, so the first sweep examines it:
/// the referenced one is kept and cleared, the orphan is deleted.
#[tokio::test(flavor = "current_thread")]
async fn blobs_of_the_previous_schema_are_swept_after_migrate() {
    let Some((store, prefix, _)) = recorded().await else {
        return;
    };
    let (kept, orphan) = (digest(10), digest(11));
    for blob in [&kept, &orphan] {
        store.put_blob(blob, b"bytes").await.expect("put");
    }
    let run = store
        .create_run(NewRun::new("sweep-legacy", json!({})))
        .await
        .expect("create");
    store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, json!({})).blobs(vec![kept.clone()]),
        )
        .await
        .expect("commit");
    // Make the database look as version 5 left it: no marker, an older version.
    store
        .blobs
        .update_many(doc! {}, doc! { "$unset": { BLOB_MARK: "" } })
        .await
        .expect("unmark");
    store
        .meta
        .update_one(
            doc! { "_id": "schema_version" },
            doc! { "$set": { "value": 5 } },
        )
        .await
        .expect("version");
    assert_eq!(
        store.purge_blobs(later()).await.expect("sweep"),
        0,
        "an unmarked blob is invisible to the sweep: that is why migrate marks them"
    );

    store.migrate().await.expect("migrate");
    assert_eq!(marked(&store).await, 2, "migrate marked both");
    assert_eq!(store.purge_blobs(later()).await.expect("sweep"), 1);
    assert!(store.blob_stored(&kept).await.expect("stored"));
    assert!(!store.blob_stored(&orphan).await.expect("stored"));
    assert_eq!(marked(&store).await, 0);
    clean(&store, &prefix).await;
}

/// The sweep's delete is conditional on the token it read: a blob re-tokened in between (a
/// commit pinning it, a purge releasing it) is left for the next sweep.
#[tokio::test(flavor = "current_thread")]
async fn a_commit_pins_the_candidates_it_references() {
    let Some((store, prefix, _)) = recorded().await else {
        return;
    };
    let blob = digest(20);
    store.put_blob(&blob, b"bytes").await.expect("put");
    let read = |store: &MongoStore| {
        let store = store.clone();
        async move {
            store
                .blobs
                .find_one(doc! { "_id": digest(20).as_str() })
                .await
                .expect("find")
                .and_then(|doc| doc.get_str(BLOB_MARK).ok().map(str::to_owned))
        }
    };
    let before = read(&store).await.expect("a candidate");
    let run = store
        .create_run(NewRun::new("sweep-pin", json!({})))
        .await
        .expect("create");
    store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, json!({})).blobs(vec![blob.clone()]),
        )
        .await
        .expect("commit");
    let after = read(&store).await.expect("still a candidate");
    assert_ne!(before, after, "the commit re-tokened the candidate");

    // A delete fenced by the stale token removes nothing.
    let stale = store
        .blobs
        .delete_many(doc! { "$or": [ { "_id": blob.as_str(), BLOB_MARK: &before } ] })
        .await
        .expect("delete");
    assert_eq!(stale.deleted_count, 0);
    assert!(store.blob_stored(&blob).await.expect("stored"));
    clean(&store, &prefix).await;
}

/// The sweep's steps and a commit, in the order a race could put them. The sweep read the
/// candidate and found it unreferenced; then the whole commit runs; then the sweep's fenced
/// delete. The commit's re-token changed the token, so the delete removes nothing.
#[tokio::test(flavor = "current_thread")]
async fn a_commit_between_the_sweeps_check_and_its_delete_keeps_the_blob() {
    let Some((store, prefix, _)) = recorded().await else {
        return;
    };
    let blob = digest(30);
    store.put_blob(&blob, b"bytes").await.expect("put");
    let page = store.sweep_read(later(), None).await.expect("read");
    assert_eq!(page.entries.len(), 1);
    let referenced = store.sweep_check(&page).await.expect("check");
    assert!(referenced.is_empty(), "no run names it yet");

    let run = store
        .create_run(NewRun::new("sweep-race-a", json!({})))
        .await
        .expect("create");
    store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, json!({})).blobs(vec![blob.clone()]),
        )
        .await
        .expect("the commit wins");

    assert_eq!(
        store
            .sweep_delete(&page, &referenced)
            .await
            .expect("delete"),
        0,
        "the token moved: the fenced delete matches nothing"
    );
    assert!(store.blob_stored(&blob).await.expect("stored"));
    assert_eq!(
        store
            .run_blobs
            .count_documents(doc! { "run_id": uuid(run.id) })
            .await
            .expect("count"),
        1
    );
    clean(&store, &prefix).await;
}

/// The other order: the sweep's delete lands after the commit inserted its reference and
/// before it re-tokened. The commit finds the blob gone, undoes what it wrote and answers a
/// conflict-class error: no run is committed naming a blob that is not there, and no reference
/// is left dangling. Storing the blob again and retrying succeeds.
#[tokio::test(flavor = "current_thread")]
async fn a_delete_between_the_commits_insert_and_its_pin_fails_the_commit() {
    let Some((store, prefix, _)) = recorded().await else {
        return;
    };
    let blob = digest(31);
    store.put_blob(&blob, b"bytes").await.expect("put");
    let page = Arc::new(store.sweep_read(later(), None).await.expect("read"));
    let referenced = Arc::new(store.sweep_check(&page).await.expect("check"));
    let deleted = Arc::new(adam_cell::Cell::new(0_u64));
    store.set_before_pin(BeforeCas(Arc::new({
        let store = store.clone();
        let (page, referenced, deleted) = (page.clone(), referenced.clone(), deleted.clone());
        move || {
            let store = store.clone();
            let (page, referenced, deleted) = (page.clone(), referenced.clone(), deleted.clone());
            Box::pin(async move {
                let n = store
                    .sweep_delete(&page, &referenced)
                    .await
                    .expect("delete");
                deleted.with(|count| *count += n);
            })
        }
    })));

    let run = store
        .create_run(NewRun::new("sweep-race-b", json!({})))
        .await
        .expect("create");
    let failed = store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Done, json!({"x": 1})).blobs(vec![blob.clone()]),
        )
        .await
        .expect_err("the blob was taken under the commit");
    assert_eq!(deleted.with(|count| *count), 1, "the sweep did delete it");
    assert_eq!(adam_error::Classify::class(&failed), ErrorClass::Conflict);
    assert!(adam_error::Classify::class(&failed).is_retryable());
    assert_eq!(
        store
            .run_blobs
            .count_documents(doc! { "run_id": uuid(run.id) })
            .await
            .expect("count"),
        0,
        "no dangling reference"
    );
    let after = store.load_run(run.id).await.expect("load").expect("exists");
    assert_eq!(after.version, run.version, "no run write happened");
    assert_eq!(after.status, RunStatus::Runnable);

    store.put_blob(&blob, b"bytes").await.expect("store again");
    store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Done, json!({"x": 1})).blobs(vec![blob.clone()]),
        )
        .await
        .expect("the retry commits");
    clean(&store, &prefix).await;
}

/// A put of a stored blob makes it ineligible until the cutoff passes the time of the put, and
/// re-tokens it, so a sweep that read it before deletes nothing. `created_at` stays the first
/// write.
#[tokio::test(flavor = "current_thread")]
async fn a_second_put_moves_the_blobs_eligibility() {
    let Some((store, prefix, _)) = recorded().await else {
        return;
    };
    let blob = digest(40);
    store.put_blob(&blob, b"bytes").await.expect("put");
    let first = store
        .blobs
        .find_one(doc! { "_id": blob.as_str() })
        .await
        .expect("find")
        .expect("stored");
    let stale = store.sweep_read(later(), None).await.expect("read");
    tokio::time::sleep(Duration::from_millis(30)).await;
    let cutoff = now();
    tokio::time::sleep(Duration::from_millis(30)).await;
    store.put_blob(&blob, b"bytes").await.expect("put again");

    assert!(
        store
            .sweep_read(cutoff, None)
            .await
            .expect("read")
            .entries
            .is_empty(),
        "put again after the cutoff: not eligible for it"
    );
    assert_eq!(
        store
            .sweep_read(later(), None)
            .await
            .expect("read")
            .entries
            .len(),
        1
    );
    assert_eq!(
        store
            .sweep_delete(&stale, &HashSet::new())
            .await
            .expect("delete"),
        0,
        "the sweep that read it before the put deletes nothing"
    );
    let second = store
        .blobs
        .find_one(doc! { "_id": blob.as_str() })
        .await
        .expect("find")
        .expect("stored");
    assert_eq!(
        first.get_datetime("created_at").unwrap(),
        second.get_datetime("created_at").unwrap(),
        "created_at is the first write"
    );
    clean(&store, &prefix).await;
}

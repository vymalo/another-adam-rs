//! A commit that loses a race, and its body rows.

use adam_core::store::now;
use adam_core::{BlobId, BodyRow, BodyWrite, NewRun, RunStatus, RunUpdate};
use serde_json::json;

use super::*;

async fn store() -> Option<(MongoStore, String)> {
    let uri = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI")?;
    let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let prefix = format!("s2a_loser_{}_", &Uuid::new_v4().simple().to_string()[..12]);
    let store = MongoStore::connect(&uri, &db)
        .await
        .expect("connect")
        .with_collection_prefix(&prefix)
        .expect("prefix");
    store.migrate().await.expect("migrate");
    Some((store, prefix))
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

/// A head naming generation `generation` with `len` rows and one file artifact, `digest`.
fn head(generation: Uuid, len: u32, digest: &BlobId) -> serde_json::Value {
    json!({
        "v": 5,
        "agent": {},
        "body": {"generation": generation.to_string(), "len": len},
        "artifacts": [{
            "name": "chart",
            "data": null,
            "file": {"filename": "c.svg", "digest": digest.as_str(), "size": 1},
        }],
    })
}

/// A loser's rows are deleted; a row the winner's head names is kept, and a reference the
/// winner's head names survives.
#[tokio::test(flavor = "current_thread")]
async fn the_loser_rows_and_refs_are_deleted_but_what_the_head_names_is_kept() {
    let Some((store, prefix)) = store().await else {
        return;
    };
    let agent = format!("loser-{}", Uuid::now_v7().simple());
    let run = store
        .create_run(NewRun::new(&agent, json!({})))
        .await
        .expect("create");
    let generation = Uuid::new_v4();
    let writer = Uuid::new_v4();
    let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
    let other = BlobId::from_hex(&"b".repeat(64)).expect("a digest");
    store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                .head(head(generation, 2, &digest))
                .body(BodyWrite {
                    generation: Some(generation),
                    rows: vec![
                        BodyRow {
                            idx: 0,
                            message: json!("winner"),
                        },
                        BodyRow {
                            idx: 1,
                            message: json!("kept"),
                        },
                    ],
                    writer,
                }),
        )
        .await
        .expect("commit");
    // The loser's rows (an append it inserted before losing) and refs.
    let loser = Uuid::new_v4();
    let rows = [2_u32, 3]
        .into_iter()
        .map(|idx| {
            body_doc(
                run.id,
                generation,
                loser,
                &BodyRow {
                    idx,
                    message: json!(format!("loser {idx}")),
                },
                now(),
            )
            .expect("a row")
        })
        .collect::<Vec<_>>();
    store
        .body
        .insert_many(&rows)
        .await
        .expect("insert the loser rows");
    let added = store
        .insert_run_blobs(run.id, &[digest.clone(), other.clone()], Uuid::new_v4())
        .await
        .expect("refs");

    store
        .delete_loser(run.id, Some((generation, loser)), &added)
        .await
        .expect("delete the loser");
    let rows = store.body_list(run.id, generation).await.expect("rows");
    assert_eq!(rows.len(), 2, "the loser's rows went, the winner's stayed");
    let refs: Vec<Document> = store
        .run_blobs
        .find(doc! { "run_id": uuid(run.id) })
        .await
        .expect("refs")
        .try_collect()
        .await
        .expect("refs");
    let digests: Vec<&str> = refs
        .iter()
        .filter_map(|doc| doc.get_str("digest").ok())
        .collect();
    assert!(
        digests.contains(&digest.as_str()),
        "the head's digest is kept"
    );
    assert!(
        !digests.contains(&other.as_str()),
        "the loser's other ref went"
    );

    // A row the winner's head names is never deleted, even with the loser's writer.
    let rows = [2_u32, 3]
        .into_iter()
        .map(|idx| {
            body_doc(
                run.id,
                generation,
                loser,
                &BodyRow {
                    idx,
                    message: json!(format!("named {idx}")),
                },
                now(),
            )
            .expect("a row")
        })
        .collect::<Vec<_>>();
    store
        .body
        .insert_many(&rows)
        .await
        .expect("insert the named rows");
    store
        .runs
        .update_one(
            doc! { "_id": uuid(run.id) },
            doc! { "$set": { "head.body.len": 4_i64, "version": 3_i64 } },
        )
        .await
        .expect("the winner names four rows, and a headless commit made the head stale");
    store
        .delete_loser(run.id, Some((generation, loser)), &[])
        .await
        .expect("delete the loser again");
    assert_eq!(
        store
            .body_list(run.id, generation)
            .await
            .expect("rows")
            .len(),
        4,
        "a row the winner's head names is kept"
    );
    clean(&store, &prefix).await;
}

/// A lost CAS with no body still cleans the references it inserted: a v4 commit's refs are
/// not left behind by a loser.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_lost_cas_without_a_body_cleans_its_refs() {
    use std::sync::Arc;

    use tokio::sync::Notify;

    let Some((store, prefix)) = store().await else {
        return;
    };
    let agent = format!("race-{}", Uuid::new_v4().simple());
    let run = store
        .create_run(NewRun::new(&agent, json!({})))
        .await
        .expect("create");
    let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
    let loser = RunUpdate::new(RunStatus::Runnable, json!({"turn": 1, "loser": true}))
        .blobs(vec![digest.clone()]);
    let started = Arc::new(Notify::new());
    let done = Arc::new(Notify::new());
    store.set_before_cas(BeforeCas(Arc::new({
        let started = started.clone();
        let done = done.clone();
        move || {
            let started = started.clone();
            let done = done.clone();
            Box::pin(async move {
                started.notify_one();
                done.notified().await;
            })
        }
    })));
    let winner_task = tokio::spawn({
        let store = store.clone();
        let started = started.clone();
        let done = done.clone();
        async move {
            started.notified().await;
            let result = store
                .commit_run(
                    run.id,
                    1,
                    RunUpdate::new(RunStatus::Runnable, json!({"turn": 1, "winner": true})),
                )
                .await;
            done.notify_one();
            result
        }
    });
    let loser_result = store.commit_run(run.id, 1, loser).await;
    let winner_result = winner_task.await.expect("the winner task");
    assert!(winner_result.is_ok(), "the winner committed");
    assert!(
        matches!(loser_result, Err(StoreError::Conflict { .. })),
        "the loser lost the CAS: {loser_result:?}"
    );
    let refs: Vec<Document> = store
        .run_blobs
        .find(doc! { "run_id": uuid(run.id) })
        .await
        .expect("refs")
        .try_collect()
        .await
        .expect("refs");
    assert!(
        refs.is_empty(),
        "the loser's reference went with its lost CAS"
    );
    clean(&store, &prefix).await;
}

/// A duplicate slot written by **another**, live attempt is not this attempt's retry: the
/// commit is a conflict, so it cannot win the CAS naming the other attempt's messages.
#[tokio::test(flavor = "current_thread")]
async fn a_live_foreign_writer_at_a_duplicate_slot_is_a_conflict() {
    let Some((store, prefix)) = store().await else {
        return;
    };
    let agent = format!("foreign-{}", Uuid::new_v4().simple());
    let run = store
        .create_run(NewRun::new(&agent, json!({})))
        .await
        .expect("create");
    let generation = Uuid::new_v4();
    let foreign = Uuid::new_v4();
    let rows = [0_u32, 1]
        .into_iter()
        .map(|idx| {
            body_doc(
                run.id,
                generation,
                foreign,
                &BodyRow {
                    idx,
                    message: json!(format!("foreign {idx}")),
                },
                now(),
            )
            .expect("a row")
        })
        .collect::<Vec<_>>();
    store
        .body
        .insert_many(&rows)
        .await
        .expect("the foreign rows");
    let loser = Uuid::new_v4();
    let err = store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                .head(head(
                    generation,
                    2,
                    &BlobId::from_hex(&"a".repeat(64)).expect("a digest"),
                ))
                .body(BodyWrite {
                    generation: Some(generation),
                    rows: vec![
                        BodyRow {
                            idx: 0,
                            message: json!("loser 0"),
                        },
                        BodyRow {
                            idx: 1,
                            message: json!("loser 1"),
                        },
                    ],
                    writer: loser,
                }),
        )
        .await
        .expect_err("a foreign writer's slot is not a retry");
    assert!(
        matches!(err, StoreError::Conflict { .. }),
        "the duplicate is a conflict: {err:?}"
    );
    let loaded = store
        .load_run(run.id)
        .await
        .expect("load")
        .expect("the run");
    assert_eq!(loaded.version, 1, "the CAS did not run");
    assert_eq!(
        store
            .body_list(run.id, generation)
            .await
            .expect("rows")
            .len(),
        2,
        "the foreign attempt's rows are untouched"
    );
    let doc = store
        .runs
        .find_one(doc! { "_id": uuid(run.id) })
        .await
        .expect("find")
        .expect("the run");
    assert!(doc.get("head").is_none(), "no head names the foreign rows");
    clean(&store, &prefix).await;
}

/// A foreign attempt that wrote the same messages at the attempted slots is adopted: the
/// commit proceeds to the CAS, the rows keep their first writer, and the head names them.
#[tokio::test(flavor = "current_thread")]
async fn an_identical_foreign_row_is_adopted() {
    let Some((store, prefix)) = store().await else {
        return;
    };
    let agent = format!("adopt-{}", Uuid::new_v4().simple());
    let run = store
        .create_run(NewRun::new(&agent, json!({})))
        .await
        .expect("create");
    let generation = Uuid::new_v4();
    let foreign = Uuid::new_v4();
    let rows = [0_u32, 1]
        .into_iter()
        .map(|idx| {
            body_doc(
                run.id,
                generation,
                foreign,
                &BodyRow {
                    idx,
                    message: json!(format!("message {idx}")),
                },
                now(),
            )
            .expect("a row")
        })
        .collect::<Vec<_>>();
    store
        .body
        .insert_many(&rows)
        .await
        .expect("the foreign rows");
    let committed = store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                .head(head(
                    generation,
                    2,
                    &BlobId::from_hex(&"a".repeat(64)).expect("a digest"),
                ))
                .body(BodyWrite {
                    generation: Some(generation),
                    rows: vec![
                        BodyRow {
                            idx: 0,
                            message: json!("message 0"),
                        },
                        BodyRow {
                            idx: 1,
                            message: json!("message 1"),
                        },
                    ],
                    writer: Uuid::new_v4(),
                }),
        )
        .await
        .expect("the identical rows are adopted");
    assert_eq!(committed.version, 2, "the CAS ran");
    assert_eq!(
        store
            .body_list(run.id, generation)
            .await
            .expect("rows")
            .len(),
        2,
        "the adopted rows are the generation"
    );
    let stored = store
        .body
        .find_one(doc! { "_id": body_id(run.id, generation, 0) })
        .await
        .expect("find")
        .expect("the row");
    assert_eq!(
        stored.get("writer"),
        Some(&generation_uuid(foreign)),
        "an adopted row is not rewritten with this attempt's writer"
    );
    let served = store
        .load_head(run.id)
        .await
        .expect("load")
        .expect("the run");
    assert_eq!(served.state["body"]["len"], 2);
    clean(&store, &prefix).await;
}

/// A differing foreign row older than the orphan grace is collected and the commit proceeds;
/// the next commit at the new version succeeds too, so the run is not wedged.
#[tokio::test(flavor = "current_thread")]
async fn an_orphaned_foreign_row_is_collected_and_the_run_moves_on() {
    let Some((store, prefix)) = store().await else {
        return;
    };
    let agent = format!("orphan-{}", Uuid::new_v4().simple());
    let run = store
        .create_run(NewRun::new(&agent, json!({})))
        .await
        .expect("create");
    let generation = Uuid::new_v4();
    let old = now() - BODY_ORPHAN_GRACE - SignedDuration::from_mins(1);
    let rows = [0_u32, 1]
        .into_iter()
        .map(|idx| {
            body_doc(
                run.id,
                generation,
                Uuid::new_v4(),
                &BodyRow {
                    idx,
                    message: json!(format!("dead {idx}")),
                },
                old,
            )
            .expect("a row")
        })
        .collect::<Vec<_>>();
    store
        .body
        .insert_many(&rows)
        .await
        .expect("the dead attempt's rows");
    let committed = store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                .head(head(
                    generation,
                    2,
                    &BlobId::from_hex(&"a".repeat(64)).expect("a digest"),
                ))
                .body(BodyWrite {
                    generation: Some(generation),
                    rows: vec![
                        BodyRow {
                            idx: 0,
                            message: json!("ours 0"),
                        },
                        BodyRow {
                            idx: 1,
                            message: json!("ours 1"),
                        },
                    ],
                    writer: Uuid::new_v4(),
                }),
        )
        .await
        .expect("the orphan is collected");
    assert_eq!(committed.version, 2, "the CAS ran after the collection");
    let stored = store.body_list(run.id, generation).await.expect("rows");
    assert_eq!(
        stored.iter().map(|row| &row.message).collect::<Vec<_>>(),
        vec![&json!("ours 0"), &json!("ours 1")],
        "the dead attempt's rows went and this attempt's are there"
    );
    let next = store
        .commit_run(
            run.id,
            committed.version,
            RunUpdate::new(RunStatus::Runnable, json!({"turn": 2})),
        )
        .await
        .expect("a second commit at the new version");
    assert_eq!(next.version, 3, "the run is not wedged");
    // A split after the orphan collection still writes a complete transcript. The headless
    // commit made the head stale, so this one compacts into a new generation: the appended row
    // and the two the orphan collection left are all there.
    let split = store
        .commit_run(
            run.id,
            next.version,
            RunUpdate::new(RunStatus::Runnable, json!({"turn": 3}))
                .head(head(
                    generation,
                    3,
                    &BlobId::from_hex(&"a".repeat(64)).expect("a digest"),
                ))
                .body(BodyWrite {
                    generation: None,
                    rows: vec![
                        BodyRow {
                            idx: 0,
                            message: json!("ours 0"),
                        },
                        BodyRow {
                            idx: 1,
                            message: json!("ours 1"),
                        },
                        BodyRow {
                            idx: 2,
                            message: json!("ours 2"),
                        },
                    ],
                    writer: Uuid::new_v4(),
                }),
        )
        .await
        .expect("a split after the orphan collection");
    assert_eq!(split.version, 4);
    let served = store
        .load_head(run.id)
        .await
        .expect("load")
        .expect("the run");
    assert_eq!(
        served.state["body"]["len"], 3,
        "the transcript gained one row"
    );
    let appended = Uuid::parse_str(
        served.state["body"]["generation"]
            .as_str()
            .expect("the store resolved a generation"),
    )
    .expect("a uuid");
    assert_eq!(
        store.body_list(run.id, appended).await.expect("rows").len(),
        3,
        "the generation holds the two rows the orphan collection left and the appended one"
    );
    clean(&store, &prefix).await;
}

/// A live foreign conflict reports the version the run reached, not the one this attempt
/// expected: a winner commits between this attempt's context read and its body insert.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_live_foreign_conflict_reports_the_version_the_run_reached() {
    use std::sync::Arc;

    use tokio::sync::Notify;

    let Some((store, prefix)) = store().await else {
        return;
    };
    let agent = format!("actual-{}", Uuid::new_v4().simple());
    let run = store
        .create_run(NewRun::new(&agent, json!({})))
        .await
        .expect("create");
    let generation = Uuid::new_v4();
    let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
    let started = Arc::new(Notify::new());
    let done = Arc::new(Notify::new());
    store.set_before_body_insert(BeforeCas(Arc::new({
        let started = started.clone();
        let done = done.clone();
        move || {
            let started = started.clone();
            let done = done.clone();
            Box::pin(async move {
                started.notify_one();
                done.notified().await;
            })
        }
    })));
    let winner_digest = digest.clone();
    let winner_task = tokio::spawn({
        let store = store.clone();
        let started = started.clone();
        let done = done.clone();
        async move {
            started.notified().await;
            let result = store
                .commit_run(
                    run.id,
                    1,
                    RunUpdate::new(RunStatus::Runnable, json!({"turn": 1, "winner": true}))
                        .head(head(generation, 1, &winner_digest))
                        .body(BodyWrite {
                            generation: Some(generation),
                            rows: vec![BodyRow {
                                idx: 0,
                                message: json!("winner"),
                            }],
                            writer: Uuid::new_v4(),
                        }),
                )
                .await;
            done.notify_one();
            result
        }
    });
    let loser = store
        .commit_run(
            run.id,
            1,
            RunUpdate::new(RunStatus::Runnable, json!({"turn": 1, "loser": true}))
                .head(head(generation, 1, &digest))
                .body(BodyWrite {
                    generation: Some(generation),
                    rows: vec![BodyRow {
                        idx: 0,
                        message: json!("loser"),
                    }],
                    writer: Uuid::new_v4(),
                }),
        )
        .await;
    let winner = winner_task.await.expect("the winner task");
    assert!(winner.is_ok(), "the winner committed: {winner:?}");
    match loser {
        Err(StoreError::Conflict {
            run: id,
            expected,
            actual,
        }) => {
            assert_eq!(id, run.id);
            assert_eq!(expected, 1);
            assert_eq!(
                actual, 2,
                "the conflict reports the version the run reached"
            );
        }
        other => panic!("the loser is a conflict: {other:?}"),
    }
    assert_eq!(
        store.body_list(run.id, generation).await.expect("rows"),
        vec![BodyRow {
            idx: 0,
            message: json!("winner"),
        }],
        "the winner's row is the one the generation holds"
    );
    clean(&store, &prefix).await;
}

/// Force a real lost race: the loser inserts its rows and refs, a hook lets the winner commit
/// in the gap, and the loser's CAS fails. The loser's rows and refs must be deleted, and the
/// winner's must survive.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_loser_path_cleans_its_rows_and_refs() {
    use std::sync::Arc;

    use tokio::sync::Notify;

    let Some((store, prefix)) = store().await else {
        return;
    };
    let agent = format!("race-{}", Uuid::now_v7().simple());
    let run = store
        .create_run(NewRun::new(&agent, json!({})))
        .await
        .expect("create");
    let generation = Uuid::new_v4();
    let winner_digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
    let loser_digest = BlobId::from_hex(&"b".repeat(64)).expect("a digest");
    store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                .head(head(generation, 2, &winner_digest))
                .body(BodyWrite {
                    generation: Some(generation),
                    rows: vec![
                        BodyRow {
                            idx: 0,
                            message: json!("winner"),
                        },
                        BodyRow {
                            idx: 1,
                            message: json!("kept"),
                        },
                    ],
                    writer: Uuid::new_v4(),
                })
                .blobs(vec![winner_digest.clone()]),
        )
        .await
        .expect("the first split");
    let loser_generation = Uuid::new_v4();
    let loser_writer = Uuid::new_v4();
    let loser = RunUpdate::new(RunStatus::Runnable, json!({"turn": 2, "loser": true}))
        .head(head(loser_generation, 2, &loser_digest))
        .body(BodyWrite {
            generation: Some(loser_generation),
            rows: vec![
                BodyRow {
                    idx: 0,
                    message: json!("loser"),
                },
                BodyRow {
                    idx: 1,
                    message: json!("lost"),
                },
            ],
            writer: loser_writer,
        })
        .blobs(vec![loser_digest.clone()]);
    let winner = RunUpdate::new(RunStatus::Runnable, json!({"turn": 2, "winner": true}))
        .head(head(generation, 4, &winner_digest))
        .body(BodyWrite {
            generation: None,
            rows: vec![
                BodyRow {
                    idx: 0,
                    message: json!("winner"),
                },
                BodyRow {
                    idx: 1,
                    message: json!("kept"),
                },
                BodyRow {
                    idx: 2,
                    message: json!("more"),
                },
                BodyRow {
                    idx: 3,
                    message: json!("rows"),
                },
            ],
            writer: Uuid::new_v4(),
        })
        .blobs(vec![winner_digest.clone()]);
    let started = Arc::new(Notify::new());
    let done = Arc::new(Notify::new());
    store.set_before_cas(BeforeCas(Arc::new({
        let started = started.clone();
        let done = done.clone();
        move || {
            let started = started.clone();
            let done = done.clone();
            Box::pin(async move {
                started.notify_one();
                done.notified().await;
            })
        }
    })));
    let winner_task = tokio::spawn({
        let store = store.clone();
        let started = started.clone();
        let done = done.clone();
        async move {
            started.notified().await;
            let result = store.commit_run(run.id, 2, winner).await;
            done.notify_one();
            result
        }
    });
    let loser_result = store.commit_run(run.id, 2, loser).await;
    let winner_result = winner_task.await.expect("the winner task");
    assert!(winner_result.is_ok(), "the winner committed");
    assert!(
        matches!(loser_result, Err(StoreError::Conflict { .. })),
        "the loser lost the CAS: {loser_result:?}"
    );
    assert!(
        store
            .body_list(run.id, loser_generation)
            .await
            .expect("rows")
            .is_empty(),
        "the loser's rows are gone"
    );
    assert_eq!(
        store
            .body_list(run.id, generation)
            .await
            .expect("rows")
            .len(),
        4,
        "the winner's rows survive"
    );
    let refs: Vec<Document> = store
        .run_blobs
        .find(doc! { "run_id": uuid(run.id) })
        .await
        .expect("refs")
        .try_collect()
        .await
        .expect("refs");
    let digests: Vec<&str> = refs
        .iter()
        .filter_map(|doc| doc.get_str("digest").ok())
        .collect();
    assert!(
        digests.contains(&winner_digest.as_str()),
        "the winner's ref stays"
    );
    assert!(
        !digests.contains(&loser_digest.as_str()),
        "the loser's ref went"
    );
    clean(&store, &prefix).await;
}

/// A loser that appends past the winner's `len` is deleted; the winner's rows (below its
/// head's `len`) survive.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_loser_past_the_winners_len_is_removed() {
    use std::sync::Arc;

    use tokio::sync::Notify;

    let Some((store, prefix)) = store().await else {
        return;
    };
    let agent = format!("race-{}", Uuid::now_v7().simple());
    let run = store
        .create_run(NewRun::new(&agent, json!({})))
        .await
        .expect("create");
    let generation = Uuid::new_v4();
    let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
    store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                .head(head(generation, 2, &digest))
                .body(BodyWrite {
                    generation: Some(generation),
                    rows: vec![
                        BodyRow {
                            idx: 0,
                            message: json!("winner"),
                        },
                        BodyRow {
                            idx: 1,
                            message: json!("kept"),
                        },
                    ],
                    writer: Uuid::new_v4(),
                })
                .blobs(vec![digest.clone()]),
        )
        .await
        .expect("the first split");
    let loser =
        RunUpdate::new(RunStatus::Runnable, json!({"turn": 2, "loser": true})).body(BodyWrite {
            generation: None,
            rows: vec![
                BodyRow {
                    idx: 0,
                    message: json!("winner"),
                },
                BodyRow {
                    idx: 1,
                    message: json!("kept"),
                },
                BodyRow {
                    idx: 2,
                    message: json!("loser"),
                },
                BodyRow {
                    idx: 3,
                    message: json!("lost"),
                },
            ],
            writer: Uuid::new_v4(),
        });
    let started = Arc::new(Notify::new());
    let done = Arc::new(Notify::new());
    store.set_before_cas(BeforeCas(Arc::new({
        let started = started.clone();
        let done = done.clone();
        move || {
            let started = started.clone();
            let done = done.clone();
            Box::pin(async move {
                started.notify_one();
                done.notified().await;
            })
        }
    })));
    let winner_task = tokio::spawn({
        let store = store.clone();
        let started = started.clone();
        let done = done.clone();
        async move {
            started.notified().await;
            // A delivery's shape: no head, no body, just the version.
            let result = store
                .commit_run(
                    run.id,
                    2,
                    RunUpdate::new(RunStatus::Runnable, json!({"turn": 2, "late": true})),
                )
                .await;
            done.notify_one();
            result
        }
    });
    let loser_result = store.commit_run(run.id, 2, loser).await;
    let winner_result = winner_task.await.expect("the winner task");
    assert!(winner_result.is_ok(), "the winner committed");
    assert!(
        matches!(loser_result, Err(StoreError::Conflict { .. })),
        "the loser lost the CAS: {loser_result:?}"
    );
    assert_eq!(
        store
            .body_list(run.id, generation)
            .await
            .expect("rows")
            .len(),
        2,
        "the loser's rows past the winner's len are gone, the winner's stay"
    );
    clean(&store, &prefix).await;
}

/// The commit context projects only the head's `body`, not its agent or artifacts.
#[tokio::test(flavor = "current_thread")]
async fn the_commit_context_reads_only_the_heads_body() {
    let Some((store, prefix)) = store().await else {
        return;
    };
    let agent = format!("context-{}", Uuid::now_v7().simple());
    let run = store
        .create_run(NewRun::new(&agent, json!({})))
        .await
        .expect("create");
    let generation = Uuid::new_v4();
    let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
    store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                .head(head(generation, 1, &digest))
                .body(BodyWrite {
                    generation: Some(generation),
                    rows: vec![BodyRow {
                        idx: 0,
                        message: json!("one"),
                    }],
                    writer: Uuid::new_v4(),
                }),
        )
        .await
        .expect("commit");
    let current = store
        .commit_context(run.id)
        .await
        .expect("context")
        .expect("the run");
    let head = current.head.expect("the head");
    assert!(head.get("body").is_some(), "the body is projected");
    assert!(
        head.get("agent").is_none(),
        "the head's agent is not transferred on every commit"
    );
    assert!(
        head.get("artifacts").is_none(),
        "the head's artifacts are not transferred on every commit"
    );
    clean(&store, &prefix).await;
}

/// A current head is served from one projected read: the `state` a v4 run may still carry
/// (here 12 MB) is not part of the answer, and the record's own fields are right.
#[tokio::test(flavor = "current_thread")]
async fn a_current_head_is_served_without_the_state() {
    let Some((store, prefix)) = store().await else {
        return;
    };
    let agent = format!("head-{}", Uuid::now_v7().simple());
    let run = store
        .create_run(NewRun::new(&agent, json!({"small": true})))
        .await
        .expect("create");
    let generation = Uuid::new_v4();
    let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
    let big = json!({"v": 1, "agent": {"big": "x".repeat(12 * 1024 * 1024)}});
    let committed = store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, big)
                .head(head(generation, 0, &digest))
                .body(BodyWrite {
                    generation: Some(generation),
                    rows: Vec::new(),
                    writer: Uuid::new_v4(),
                }),
        )
        .await
        .expect("commit");

    let served = store
        .load_head(run.id)
        .await
        .expect("load")
        .expect("the run");
    assert_eq!(served.id, run.id);
    assert_eq!(served.agent, agent);
    assert_eq!(served.status, RunStatus::Runnable);
    assert_eq!(served.version, committed.version);
    assert_eq!(served.state["v"], 5, "the head is served");
    assert_eq!(served.state["body"]["len"], 0);
    assert!(
        served.state.get("big").is_none(),
        "the v4 state's bytes are not in the answer"
    );
    let bytes = serde_json::to_vec(&served.state).expect("json").len();
    assert!(bytes < 2 * 1024, "the head is small: {bytes} bytes");
    clean(&store, &prefix).await;
}

/// A stale head (a headless commit since) is not served: the second, full read returns the
/// whole state, 12 MB of it included.
#[tokio::test(flavor = "current_thread")]
async fn a_stale_head_reads_the_whole_state() {
    let Some((store, prefix)) = store().await else {
        return;
    };
    let agent = format!("stale-{}", Uuid::now_v7().simple());
    let run = store
        .create_run(NewRun::new(&agent, json!({})))
        .await
        .expect("create");
    let generation = Uuid::new_v4();
    let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
    let with_head = store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, json!({"turn": 1}))
                .head(head(generation, 1, &digest))
                .body(BodyWrite {
                    generation: Some(generation),
                    rows: vec![BodyRow {
                        idx: 0,
                        message: json!("one"),
                    }],
                    writer: Uuid::new_v4(),
                }),
        )
        .await
        .expect("commit");
    // A headless commit: the head stays at the previous version, the state moves on.
    let big = json!({"v": 1, "agent": {"big": "x".repeat(12 * 1024 * 1024)}});
    let stale = store
        .commit_run(
            run.id,
            with_head.version,
            RunUpdate::new(RunStatus::Parked, big.clone()),
        )
        .await
        .expect("the headless commit");

    let served = store
        .load_head(run.id)
        .await
        .expect("load")
        .expect("the run");
    assert_eq!(served.version, stale.version);
    assert_eq!(served.status, RunStatus::Parked);
    assert_eq!(served.state, big, "the whole state is served");
    clean(&store, &prefix).await;
}

/// `"head": null` is not a head, even at the current version: the whole state is served.
#[tokio::test(flavor = "current_thread")]
async fn a_null_head_falls_back_to_the_whole_state() {
    let Some((store, prefix)) = store().await else {
        return;
    };
    let agent = format!("null-head-{}", Uuid::now_v7().simple());
    let run = store
        .create_run(NewRun::new(&agent, json!({"start": true})))
        .await
        .expect("create");
    let generation = Uuid::new_v4();
    let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
    let state = json!({"v": 1, "agent": {"turn": 1}});
    let committed = store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, state.clone())
                .head(head(generation, 0, &digest))
                .body(BodyWrite {
                    generation: Some(generation),
                    rows: Vec::new(),
                    writer: Uuid::new_v4(),
                }),
        )
        .await
        .expect("commit");
    // The document a hand-written or migrated run can hold: the version says the head is
    // current, but the head itself is null.
    store
        .runs
        .update_one(
            doc! { "_id": uuid(run.id) },
            doc! { "$set": { "head": Bson::Null } },
        )
        .await
        .expect("the null head");

    let served = store
        .load_head(run.id)
        .await
        .expect("load")
        .expect("the run");
    assert_eq!(served.version, committed.version);
    assert_eq!(served.state, state, "the whole state, not null");
    clean(&store, &prefix).await;
}

/// The current-head path is one projected `find`: `state` is never asked for, so a v4 state a
/// run still carries is not transferred. The driver's command monitor is the witness.
#[tokio::test(flavor = "current_thread")]
async fn load_head_projects_the_head_and_never_the_state() {
    use std::sync::Arc;

    use mongodb::Client;
    use mongodb::event::EventHandler;
    use mongodb::event::command::CommandEvent;
    use mongodb::options::ClientOptions;

    let Some(uri) = adam_core::testing::test_env("ADAM_TEST_MONGODB_URI") else {
        return;
    };
    let db = std::env::var("ADAM_TEST_MONGODB_DB").unwrap_or_else(|_| "adam_test".into());
    let prefix = format!("head_proj_{}_", &Uuid::new_v4().simple().to_string()[..12]);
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

    let agent = format!("proj-{}", Uuid::now_v7().simple());
    let run = store
        .create_run(NewRun::new(&agent, json!({"small": true})))
        .await
        .expect("create");
    let generation = Uuid::new_v4();
    let digest = BlobId::from_hex(&"a".repeat(64)).expect("a digest");
    let big = json!({"v": 1, "agent": {"big": "x".repeat(12 * 1024 * 1024)}});
    store
        .commit_run(
            run.id,
            run.version,
            RunUpdate::new(RunStatus::Runnable, big)
                .head(head(generation, 0, &digest))
                .body(BodyWrite {
                    generation: Some(generation),
                    rows: Vec::new(),
                    writer: Uuid::new_v4(),
                }),
        )
        .await
        .expect("commit");

    seen.with(|state| state.clear());
    let served = store
        .load_head(run.id)
        .await
        .expect("load")
        .expect("the run");
    assert_eq!(served.state["v"], 5, "the head is served");

    // Take the guard, copy what the assertions need, and release it before the await below
    // (the command handler locks the same mutex).
    let (finds, state, head, head_version) = {
        seen.with(|commands| {
            let runs = format!("{prefix}runs");
            let finds: Vec<&Document> = commands
                .iter()
                .filter(|c| c.get_str("find").ok() == Some(runs.as_str()))
                .collect();
            let projection = finds
                .first()
                .and_then(|c| c.get_document("projection").ok());
            (
                finds.len(),
                projection.and_then(|p| p.get_i32("state").ok()),
                projection.and_then(|p| p.get_i32("head").ok()),
                projection.and_then(|p| p.get_i32("head_version").ok()),
            )
        })
    };
    assert_eq!(finds, 1, "one find for the current head");
    assert_eq!(state, None, "state is never asked for");
    assert_eq!(head, Some(1));
    assert_eq!(head_version, Some(1));
    clean(&store, &prefix).await;
}

//! The conformance suite against the in-folder adapter, and what only a folder can prove: a
//! restart on the same folder reads what was written, a fresh folder reads nothing, and the files
//! are plain JSON.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use adam_cell::Cell;
use adam_cell::OnceCell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use adam_core::Timestamp;
use adam_memory::{
    AttemptDraft, AttemptId, Changes, Cursor, DynSiMemory, FolderSiMemory, MemoryError,
    Observation, Outcome, Scrubber, Settings, SiMemory,
};
use adam_memory_testkit::{Plan, draft, scope};
use tempfile::TempDir;

/// The temp directories the suite's stores read from. The generated tests keep no handle, so the
/// test binary holds them until it exits.
fn kept() -> &'static Cell<Vec<TempDir>> {
    static KEPT: OnceCell<Cell<Vec<TempDir>>> = OnceCell::const_new();
    adam_cell::get_or_init(&KEPT, Default::default)
}

async fn make(plan: &Plan) -> DynSiMemory {
    let dir = TempDir::new().expect("a temp dir");
    let store = FolderSiMemory::open(dir.path(), plan.settings.clone()).expect("open the folder");
    kept().with(|state| state.push(dir));
    Arc::new(store)
}

adam_memory_testkit::si_memory_conformance!(crate::make);

fn settings() -> Settings {
    Settings::new(Scrubber::new(|text| text.to_owned()))
}

fn one_draft() -> AttemptDraft {
    draft("the lockfile is stale", "run/tool:1")
        .remedy("regenerate the lockfile")
        .predicted("the build resolves its dependencies")
}

#[tokio::test]
async fn a_restart_on_the_same_folder_reads_what_was_written() {
    let dir = TempDir::new().unwrap();
    let scope = scope("restart");
    {
        let store = FolderSiMemory::open(dir.path(), settings()).unwrap();
        store.record(&scope, one_draft()).await.unwrap();
    }
    let reopened = FolderSiMemory::open(dir.path(), settings()).unwrap();
    let recalled = reopened.recall(&scope).await.unwrap();
    assert_eq!(recalled.len(), 1);
    assert_eq!(recalled[0].root_cause, "the lockfile is stale");
    assert_eq!(recalled[0].attempts[0].id, AttemptId::new("run/tool:1"));
    assert!(recalled[0].created <= Timestamp::now());
}

#[tokio::test]
async fn a_fresh_folder_reads_nothing() {
    let dir = TempDir::new().unwrap();
    let store = FolderSiMemory::open(dir.path(), settings()).unwrap();
    assert!(store.recall(&scope("fresh")).await.unwrap().is_empty());
    assert_eq!(
        store
            .sweep(&scope("fresh"), Timestamp::now())
            .await
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn the_folder_holds_plain_json_files() {
    let dir = TempDir::new().unwrap();
    let store = FolderSiMemory::open(dir.path(), settings()).unwrap();
    store.record(&scope("files"), one_draft()).await.unwrap();
    let files = json_files(dir.path());
    assert_eq!(files.len(), 1, "one problem is one JSON file");
    let text = std::fs::read_to_string(&files[0]).unwrap();
    let value: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(value.get("scope").is_some(), "{text}");
    assert_eq!(
        value["problem"]["root_cause"],
        serde_json::json!("the lockfile is stale")
    );
}

#[tokio::test]
async fn two_scopes_share_a_folder_and_a_restart_keeps_them_apart() {
    let dir = TempDir::new().unwrap();
    let agent_scope = scope("two-scopes");
    let repository_scope = adam_memory_testkit::repository_scope("two-scopes");
    {
        let store = FolderSiMemory::open(dir.path(), settings()).unwrap();
        store.record(&agent_scope, one_draft()).await.unwrap();
        store
            .record(
                &repository_scope,
                draft("the repository's tests flake", "run/tool:2"),
            )
            .await
            .unwrap();
    }
    let reopened = FolderSiMemory::open(dir.path(), settings()).unwrap();
    assert_eq!(reopened.recall(&agent_scope).await.unwrap().len(), 1);
    assert_eq!(reopened.recall(&repository_scope).await.unwrap().len(), 1);
    assert_eq!(json_files(dir.path()).len(), 2, "a directory per scope");
}

#[tokio::test]
async fn a_corrupt_file_is_reported_not_served() {
    let dir = TempDir::new().unwrap();
    let store = FolderSiMemory::open(dir.path(), settings()).unwrap();
    store.record(&scope("corrupt"), one_draft()).await.unwrap();
    let file = json_files(dir.path()).remove(0);
    std::fs::write(&file, "{ not json").unwrap();
    let error = store.recall(&scope("corrupt")).await.unwrap_err();
    assert!(matches!(error, MemoryError::Corrupt { .. }), "{error}");
}

/// The scope a file belongs to is checked on the write path too, not only on `recall`/`sweep`:
/// a copied folder must not let one scope extend, or silently re-stamp, another scope's problem.
#[tokio::test]
async fn a_write_never_extends_or_restamps_another_scopes_file() {
    let dir = TempDir::new().unwrap();
    let alpha = scope("alpha");
    let beta = scope("beta");
    let store = FolderSiMemory::open(dir.path(), settings()).unwrap();

    store.record(&alpha, one_draft()).await.unwrap();
    let alpha_file = json_files(dir.path()).remove(0);
    store.record(&beta, one_draft()).await.unwrap();
    let beta_file = json_files(dir.path())
        .into_iter()
        .find(|path| path != &alpha_file)
        .expect("beta's own file");

    // The same problem file, now in beta's folder: a copied folder, in miniature.
    std::fs::copy(&alpha_file, &beta_file).unwrap();

    let error = store
        .record(&beta, draft("the lockfile is stale", "run/tool:2"))
        .await
        .unwrap_err();
    assert!(
        matches!(&error, MemoryError::Corrupt { reason, .. } if reason.contains("another scope")),
        "{error}"
    );

    let error = store
        .observe(
            &beta,
            &AttemptId::new("run/tool:1"),
            Observation::new(Outcome::Success, "the build resolved"),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(&error, MemoryError::Corrupt { reason, .. } if reason.contains("another scope")),
        "{error}"
    );
}

fn json_files(root: &Path) -> Vec<PathBuf> {
    let mut files = Vec::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                pending.push(path);
            } else if path.extension().and_then(|extension| extension.to_str()) == Some("json") {
                files.push(path);
            }
        }
    }
    files.sort();
    files
}

/// An agent is a single main process: a second memory over one folder is refused, and the folder
/// is free again once the first is dropped.
#[tokio::test]
async fn a_second_open_of_one_folder_is_refused_until_the_first_is_dropped() {
    use adam_error::{Classify, ErrorClass};
    let dir = TempDir::new().unwrap();
    let first = FolderSiMemory::open(dir.path(), settings()).unwrap();
    let Err(refused) = FolderSiMemory::open(dir.path(), settings()) else {
        panic!("a second open of a held folder succeeded");
    };
    assert!(matches!(refused, MemoryError::Locked { .. }), "{refused}");
    assert_eq!(refused.class(), ErrorClass::Invalid);
    let message = refused.to_string();
    assert!(
        message.contains(&dir.path().display().to_string()) && message.contains("single process"),
        "{message}"
    );
    drop(first);
    FolderSiMemory::open(dir.path(), settings()).unwrap();
}

/// The files of a folder with this extension.
fn files(root: &Path, extension: &str) -> Vec<PathBuf> {
    let dirs = std::fs::read_dir(root).unwrap().map(|e| e.unwrap().path());
    dirs.filter(|path| path.is_dir())
        .flat_map(|dir| std::fs::read_dir(dir).unwrap())
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|kind| kind == extension))
        .collect()
}

/// What `from` says to `to` as text, the way a link between two machines carries it.
async fn send(from: &FolderSiMemory, to: &FolderSiMemory, since: Option<&Cursor>) -> Cursor {
    let scope = scope("two-devices");
    let line = serde_json::to_string(&from.changes(&scope, since).await.unwrap()).unwrap();
    let told: Changes = serde_json::from_str(&line).unwrap();
    for change in told.changes {
        to.apply(&scope, change).await.unwrap();
    }
    told.next
}

/// ADR 0107 M5's acceptance: two folders converge over an in-memory link, a forget on one hides the
/// entry on the other at once, and all of it holds after a restart.
#[tokio::test]
async fn two_folders_converge_over_a_link_and_a_forget_reaches_both() {
    let (laptop_dir, cloud_dir) = (TempDir::new().unwrap(), TempDir::new().unwrap());
    let scope = scope("two-devices");
    let open = |dir: &TempDir| FolderSiMemory::open(dir.path(), settings()).unwrap();
    let (laptop, cloud) = (open(&laptop_dir), open(&cloud_dir));
    laptop.record(&scope, one_draft()).await.unwrap();
    let taken = draft("the port is taken", "run/tool:2");
    cloud.record(&scope, taken).await.unwrap();
    let heard = send(&laptop, &cloud, None).await;
    send(&cloud, &laptop, None).await;
    let both = laptop.recall(&scope).await.unwrap();
    assert_eq!(both.len(), 2);
    assert_eq!(both, cloud.recall(&scope).await.unwrap());

    assert!(cloud.forget(&scope, "the lockfile is stale").await.unwrap());
    send(&cloud, &laptop, None).await;
    let left = laptop.recall(&scope).await.unwrap();
    assert_eq!(left.len(), 1);
    assert_eq!(left[0].root_cause, "the port is taken");

    // The text is gone from both disks, the tombstone's file included.
    for dir in [&laptop_dir, &cloud_dir] {
        let (problems, tombstones) = (files(dir.path(), "json"), files(dir.path(), "gone"));
        assert_eq!((problems.len(), tombstones.len()), (1, 1));
        for file in problems.iter().chain(&tombstones) {
            assert!(!file.display().to_string().contains("lockfile"));
            assert!(!std::fs::read_to_string(file).unwrap().contains("lockfile"));
        }
    }

    // A restart is the same copy: its cursor still works, and the forgotten stays so.
    drop((laptop, cloud));
    let (laptop, cloud) = (open(&laptop_dir), open(&cloud_dir));
    assert_eq!(laptop.recall(&scope).await.unwrap(), left);
    let told = laptop.changes(&scope, Some(&heard)).await.unwrap();
    assert_eq!(
        told.changes.len(),
        2,
        "the port's problem and the tombstone"
    );
    laptop.record(&scope, one_draft()).await.unwrap();
    send(&laptop, &cloud, None).await;
    assert_eq!(
        cloud.recall(&scope).await.unwrap().len(),
        2,
        "a new problem"
    );
}

/// A folder from before the copies: its files have no stamp, and are this copy's own.
#[tokio::test]
async fn a_folder_from_before_the_copies_reads_and_tells_its_problems() {
    let dir = TempDir::new().unwrap();
    let scope = scope("two-devices");
    drop({
        let store = FolderSiMemory::open(dir.path(), settings()).unwrap();
        store.record(&scope, one_draft()).await.unwrap();
        store
    });
    let file = json_files(dir.path()).remove(0);
    let mut stored: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&file).unwrap()).unwrap();
    for stamp in ["epoch", "version", "seq"] {
        stored.as_object_mut().unwrap().remove(stamp).unwrap();
    }
    std::fs::write(&file, stored.to_string()).unwrap();
    std::fs::remove_file(dir.path().join(".origin")).unwrap();

    let store = FolderSiMemory::open(dir.path(), settings()).unwrap();
    let other_dir = TempDir::new().unwrap();
    let other = FolderSiMemory::open(other_dir.path(), settings()).unwrap();
    send(&store, &other, None).await;
    store
        .record(&scope, draft("the lockfile is stale", "run/tool:2"))
        .await
        .unwrap();
    send(&store, &other, None).await;
    let held = other.recall(&scope).await.unwrap();
    assert_eq!(held[0].attempts.len(), 2);
    assert_eq!(held, store.recall(&scope).await.unwrap());
}

/// A crash between a tombstone and the files it covers leaves a file behind: it is never served,
/// and it goes.
#[tokio::test]
async fn a_forgotten_file_that_outlived_a_crash_is_never_served() {
    let dir = TempDir::new().unwrap();
    let scope = scope("two-devices");
    let store = FolderSiMemory::open(dir.path(), settings()).unwrap();
    store.record(&scope, one_draft()).await.unwrap();
    let file = json_files(dir.path()).remove(0);
    let bytes = std::fs::read(&file).unwrap();
    store.forget(&scope, "the lockfile is stale").await.unwrap();
    std::fs::write(&file, bytes).unwrap();
    assert!(store.recall(&scope).await.unwrap().is_empty());
    assert!(!file.exists());
}

/// A damaged file stops what needs it and nothing else; a damaged tombstone stops everything,
/// because what it forgot could come back.
#[tokio::test]
async fn a_damaged_file_stops_only_what_needs_it() {
    let dir = TempDir::new().unwrap();
    let scope = scope("two-devices");
    let store = FolderSiMemory::open(dir.path(), settings()).unwrap();
    store.record(&scope, one_draft()).await.unwrap();
    std::fs::write(json_files(dir.path()).remove(0), "{ not json").unwrap();
    let taken = "the port is taken";
    store
        .record(&scope, draft(taken, "run/tool:2"))
        .await
        .unwrap();
    assert!(store.forget(&scope, taken).await.unwrap());
    for refused in [
        store.forget(&scope, "the lockfile is stale").await.err(),
        store.record(&scope, one_draft()).await.err(),
        store.changes(&scope, None).await.err(),
    ] {
        assert!(matches!(refused, Some(MemoryError::Corrupt { .. })));
    }

    std::fs::write(files(dir.path(), "gone").remove(0), "").unwrap();
    let refused = store.record(&scope, draft(taken, "run/tool:3")).await;
    assert!(matches!(refused, Err(MemoryError::Corrupt { .. })));
}

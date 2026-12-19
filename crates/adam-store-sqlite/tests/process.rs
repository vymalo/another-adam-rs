//! One process per file: a second process is refused, and a killed one leaves claimable runs.
//!
//! The child is this test binary, re-executed with `--ignored --exact`: it opens the same file,
//! claims the run with an hour-long lease and waits to be killed. The parent refuses to open the
//! file while the child holds it, then `SIGKILL`s the child (`TerminateProcess` on Windows) and proves the run is claimable at
//! once — the operating system released the lock, and `migrate` cleared the dead lease.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::unix::process::ExitStatusExt;

use adam_core::store::now;
use adam_core::{ClaimScope, NewRun, Store, StoreError};
use adam_store_sqlite::SqliteStore;
use jiff::SignedDuration;
use serde_json::json;
use uuid::Uuid;

fn unique(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    std::fs::create_dir_all(dir).expect("the test target directory");
    dir.join(format!("{name}-{}.sqlite", Uuid::new_v4()))
}

fn lock_of(path: &Path) -> PathBuf {
    let mut lock = path.as_os_str().to_os_string();
    lock.push(".lock");
    PathBuf::from(lock)
}

/// Kills and reaps the child on every path, including a panic before the explicit kill: a leaked
/// child would keep the test's stdout pipe open and hang the harness (and hold the database lock).
struct KillOnDrop(std::process::Child);

impl Drop for KillOnDrop {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn a_second_process_is_refused_and_a_killed_ones_leases_are_claimable() {
    let database = unique("process");
    let marker = unique("process-marker");
    let agent = format!("agent-{}", Uuid::new_v4());
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");

    // This process creates the run and closes the file, so the child can take the lock.
    let run = runtime.block_on(async {
        let store = SqliteStore::open(&database).expect("open");
        store.migrate().await.expect("migrate");
        store
            .create_run(NewRun::new(&agent, json!({"turn": 0})))
            .await
            .expect("create the run")
    });

    let mut child = KillOnDrop(
        Command::new(std::env::current_exe().expect("the test binary"))
            .args([
                "--exact",
                "a_child_process_holds_the_store",
                "--ignored",
                "--nocapture",
            ])
            .env("ADAM_SQLITE_CHILD_DB", &database)
            .env("ADAM_SQLITE_CHILD_MARKER", &marker)
            .env("ADAM_SQLITE_CHILD_AGENT", &agent)
            .stdout(Stdio::inherit())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn the child"),
    );

    // Wait until the child has claimed the run: the marker is written after the claim.
    let deadline = Instant::now() + Duration::from_secs(30);
    while !marker.exists() {
        if let Some(status) = child.0.try_wait().expect("poll the child") {
            panic!("the child exited before it claimed a run: {status}");
        }
        assert!(
            Instant::now() < deadline,
            "the child never claimed a run within 30 s"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    // The lock is held by another process: fail closed, and say why.
    let refused = SqliteStore::open(&database).expect_err("a second process must be refused");
    assert!(
        matches!(refused, StoreError::InvalidInput(_)),
        "{refused:?}"
    );
    assert!(
        refused
            .to_string()
            .contains("already open by another process"),
        "{refused}"
    );

    // SIGKILL: the child cannot clean up, so only the operating system can release the lock.
    child.0.kill().expect("kill the child");
    let _status = child.0.wait().expect("reap the child");
    #[cfg(unix)]
    assert_eq!(
        _status.signal(),
        Some(9),
        "the child must die of SIGKILL, so the lock is released by the kernel and not by a guard"
    );

    // A restart opens at once, and the dead process's hour-long lease does not block the claim.
    runtime.block_on(async {
        let store = SqliteStore::open(&database).expect("the file is free after the kill");
        store.migrate().await.expect("migrate after the kill");
        let leases = store
            .claim_due(
                std::slice::from_ref(&agent),
                "parent",
                ClaimScope::Any,
                &[],
                now() + SignedDuration::from_secs(1),
                Duration::from_secs(30),
                10,
            )
            .await
            .expect("claim after the kill");
        assert_eq!(
            leases.len(),
            1,
            "the killed process's run is claimable at once"
        );
        assert_eq!(leases[0].run.id, run.id);
        assert_eq!(leases[0].worker, "parent");
    });

    let _ = std::fs::remove_file(&database);
    let _ = std::fs::remove_file(&marker);
    let _ = std::fs::remove_file(lock_of(&database));
}

/// A second name for one database file (a symlink, or a path with `..`) takes the same lock: the
/// lock is on the file's real path, not on the spelling of the `DATABASE_URL`.
#[cfg(unix)]
fn a_second_name_for_the_same_file_is_refused() {
    let database = unique("symlink-target");
    let link = unique("symlink-name");
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let first = runtime.block_on(async {
        let store = SqliteStore::open(&database).expect("open the file");
        store.migrate().await.expect("migrate");
        store
    });
    std::os::unix::fs::symlink(&database, &link).expect("a symlink to the database");

    let refused =
        SqliteStore::open(&link).expect_err("a second name for the same file must be refused");
    assert!(
        matches!(refused, StoreError::InvalidInput(_)),
        "{refused:?}"
    );
    assert!(
        refused
            .to_string()
            .contains("already open by another process"),
        "{refused}"
    );

    // Once the first store is closed, the link opens the same file.
    drop(first);
    let second = SqliteStore::open(&link).expect("the link opens once the file is free");
    drop(second);

    let _ = std::fs::remove_file(&database);
    let _ = std::fs::remove_file(&link);
    let _ = std::fs::remove_file(lock_of(&database));
}

/// A path with `..` is a second name for one file on every platform: it takes the same lock. (A symlink needs a
/// privilege on Windows, so the symlink check above is Unix only.)
fn a_path_with_dot_dot_is_refused() {
    let database = unique("dotdot-target");
    let name = database
        .parent()
        .expect("a parent")
        .join("..")
        .join(
            database
                .parent()
                .and_then(Path::file_name)
                .expect("a directory name"),
        )
        .join(database.file_name().expect("a file name"));
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let first = runtime.block_on(async {
        let store = SqliteStore::open(&database).expect("open the file");
        store.migrate().await.expect("migrate");
        store
    });

    let refused =
        SqliteStore::open(&name).expect_err("a second name for the same file must be refused");
    assert!(
        matches!(refused, StoreError::InvalidInput(_)),
        "{refused:?}"
    );
    assert!(
        refused
            .to_string()
            .contains("already open by another process"),
        "{refused}"
    );

    drop(first);
    drop(SqliteStore::open(&name).expect("the second name opens once the file is free"));

    let _ = std::fs::remove_file(&database);
    let _ = std::fs::remove_file(lock_of(&database));
}

/// The checks, one after the other, in one test. They must not run on two threads: `fork` copies every open
/// file descriptor until the child calls `exec`, and a `flock` belongs to the open file description, so a child
/// spawned by the first check keeps a concurrent check's lock alive for a moment after that check dropped its
/// store, and the reopen after the drop is refused.
#[test]
fn one_process_per_file() {
    a_second_process_is_refused_and_a_killed_ones_leases_are_claimable();
    #[cfg(unix)]
    a_second_name_for_the_same_file_is_refused();
    a_path_with_dot_dot_is_refused();
}

/// The child half of [`a_second_process_is_refused_and_a_killed_ones_leases_are_claimable`].
/// Ignored, so only the parent's re-execution runs it.
#[test]
#[ignore = "spawned by one_process_per_file"]
fn a_child_process_holds_the_store() {
    let database = std::env::var("ADAM_SQLITE_CHILD_DB").expect("the child database");
    let marker = std::env::var("ADAM_SQLITE_CHILD_MARKER").expect("the child marker");
    let agent = std::env::var("ADAM_SQLITE_CHILD_AGENT").expect("the child agent");
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    runtime.block_on(async {
        let store = SqliteStore::open(&database).expect("the child opens the file");
        store.migrate().await.expect("the child migrates");
        let leases = store
            .claim_due(
                std::slice::from_ref(&agent),
                "child",
                ClaimScope::Any,
                &[],
                now() + SignedDuration::from_secs(1),
                Duration::from_secs(3600),
                10,
            )
            .await
            .expect("the child claims the run");
        assert_eq!(leases.len(), 1, "the child claims the run");
        std::fs::write(&marker, b"claimed").expect("write the marker");
        // Wait to be killed: a clean exit would release the lock the test wants to observe.
        std::future::pending::<()>().await;
    });
}

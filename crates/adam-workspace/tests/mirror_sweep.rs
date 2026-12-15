//! The sweep of idle mirrors (ADR 0041, the amendment on decision 3; issue 122): an idle mirror
//! goes, a mirror in use stays, and nothing is swept with no idle time to ask for. Local bare
//! remotes, no network.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use adam_workspace::{PersonLabel, RepoRef, StaticToken, Workspaces};
use tempfile::TempDir;

const ADA: &str = "ada_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const TOKEN: &str = "ghp_FAKEtoken0123456789abcdefghijklmnop";
const DAY: Duration = Duration::from_secs(86_400);
const TTL: Duration = Duration::from_secs(30 * 86_400);

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_AUTHOR_NAME", "Seed")
        .env("GIT_AUTHOR_EMAIL", "seed@example.com")
        .env("GIT_COMMITTER_NAME", "Seed")
        .env("GIT_COMMITTER_EMAIL", "seed@example.com")
        .output()
        .expect("git runs");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

struct Fixture {
    tmp: TempDir,
    root: PathBuf,
    repo: RepoRef,
    shared: Workspaces,
}

impl Fixture {
    fn new() -> Self {
        let tmp = tempfile::tempdir().unwrap();
        let remote = tmp.path().join("remote.git");
        let seed = tmp.path().join("seed");
        std::fs::create_dir_all(&remote).unwrap();
        std::fs::create_dir_all(&seed).unwrap();
        git(
            &remote,
            &["init", "--bare", "--quiet", "--initial-branch=main"],
        );
        git(&seed, &["init", "--quiet", "--initial-branch=main"]);
        std::fs::write(seed.join("README.md"), "hello\n").unwrap();
        git(&seed, &["add", "-A"]);
        git(&seed, &["commit", "--quiet", "-m", "seed"]);
        git(
            &seed,
            &["remote", "add", "origin", remote.to_str().unwrap()],
        );
        git(&seed, &["push", "--quiet", "origin", "main"]);
        let root = tmp.path().join("workspaces");
        let shared = Workspaces::new(root.clone(), Arc::new(StaticToken::new(TOKEN)));
        Self {
            repo: RepoRef::new(remote.to_str().unwrap(), "main"),
            tmp,
            root,
            shared,
        }
    }

    /// A run that works in the repository, and its mirror.
    async fn run_in(&self, ws: &Workspaces, run: &str) -> PathBuf {
        let slot = ws
            .run(run)
            .unwrap()
            .add_repository(&self.repo)
            .await
            .unwrap();
        slot.worktree().unwrap().mirror().to_path_buf()
    }
}

/// Make `mirror` look as if nothing had used it for `age`: its lock file and `HEAD`.
fn age(mirror: &Path, age: Duration) {
    let then = SystemTime::now() - age;
    let mut lock = mirror.as_os_str().to_owned();
    lock.push(".lock");
    for path in [PathBuf::from(lock), mirror.join("HEAD")] {
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        file.set_modified(then).unwrap();
    }
}

/// Sweep until something is removed, at most a second. A `git` child that was forked while the
/// mirror was locked can hold the lock for an instant after its parent let go (the descriptor closes
/// at `exec`), so a sweep right after an operation may see the mirror as locked and leave it for the
/// next sweep: that is the safe side, and a test that expects a removal waits for it.
async fn sweep_until_removed(ws: &Workspaces) -> adam_workspace::MirrorSweep {
    for _ in 0..50 {
        let report = ws.sweep_idle_mirrors(TTL).await.unwrap();
        if !report.removed.is_empty() {
            return report;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    ws.sweep_idle_mirrors(TTL).await.unwrap()
}

#[tokio::test]
async fn an_idle_mirror_is_removed_and_made_again_by_the_next_run() {
    let f = Fixture::new();
    let mirror = f.run_in(&f.shared, "run-one").await;
    f.shared.run("run-one").unwrap().remove().await.unwrap();
    age(&mirror, 40 * DAY);

    let report = sweep_until_removed(&f.shared).await;
    assert_eq!(report.removed.len(), 1, "{report:?}");
    assert!(!mirror.exists(), "the idle mirror is gone");

    // The next run makes it again from the remote.
    let again = f.run_in(&f.shared, "run-two").await;
    assert_eq!(again, mirror);
    assert!(mirror.join("HEAD").exists());
}

#[tokio::test]
async fn a_mirror_used_within_the_idle_time_stays() {
    let f = Fixture::new();
    let mirror = f.run_in(&f.shared, "run-one").await;
    f.shared.run("run-one").unwrap().remove().await.unwrap();
    age(&mirror, 10 * DAY);

    let report = f.shared.sweep_idle_mirrors(TTL).await.unwrap();
    assert!(report.removed.is_empty(), "{report:?}");
    assert_eq!(report.fresh, 1);
    assert!(mirror.exists());
}

#[tokio::test]
async fn a_mirror_with_a_run_on_it_stays_however_idle() {
    let f = Fixture::new();
    // The run's workspace is not removed: a worktree is on the mirror.
    let mirror = f.run_in(&f.shared, "run-active").await;
    age(&mirror, 400 * DAY);

    let report = f.shared.sweep_idle_mirrors(TTL).await.unwrap();
    assert!(report.removed.is_empty(), "{report:?}");
    assert_eq!(report.in_use, 1);
    assert!(
        mirror
            .join("worktrees")
            .read_dir()
            .unwrap()
            .next()
            .is_some()
    );
    assert!(f.root.join("workspaces/run-active").exists());
}

#[tokio::test]
async fn a_mirror_whose_lock_is_held_stays() {
    let f = Fixture::new();
    let mirror = f.run_in(&f.shared, "run-one").await;
    f.shared.run("run-one").unwrap().remove().await.unwrap();
    age(&mirror, 40 * DAY);

    // Another process holds the lock: a file lock from a second file description conflicts.
    let mut lock = mirror.as_os_str().to_owned();
    lock.push(".lock");
    let held = std::fs::OpenOptions::new().write(true).open(&lock).unwrap();
    held.lock().unwrap();

    let report = f.shared.sweep_idle_mirrors(TTL).await.unwrap();
    assert!(report.removed.is_empty(), "{report:?}");
    assert_eq!(report.in_use, 1);
    assert!(mirror.exists());

    drop(held);
    let report = sweep_until_removed(&f.shared).await;
    assert_eq!(report.removed.len(), 1, "{report:?}");
}

#[tokio::test]
async fn a_mirror_that_holds_unpushed_commits_stays() {
    let f = Fixture::new();
    let slot = f
        .shared
        .run("run-one")
        .unwrap()
        .add_repository(&f.repo)
        .await
        .unwrap();
    let wt = slot.worktree().unwrap();
    std::fs::write(wt.path().join("idea.txt"), "never pushed\n").unwrap();
    git(wt.path(), &["add", "-A"]);
    git(wt.path(), &["commit", "--quiet", "-m", "only here"]);
    let mirror = wt.mirror().to_path_buf();
    // The workspace goes (forced); the branch with the commit stays in the mirror.
    f.shared.run("run-one").unwrap().remove().await.unwrap();
    age(&mirror, 400 * DAY);

    let report = f.shared.sweep_idle_mirrors(TTL).await.unwrap();
    assert!(report.removed.is_empty(), "{report:?}");
    assert_eq!(report.in_use, 1);
    assert!(mirror.exists());
}

#[tokio::test]
async fn shared_and_person_mirrors_are_swept_alike_and_only_the_idle_one_goes() {
    let f = Fixture::new();
    let people =
        Workspaces::new(f.root.clone(), Arc::new(StaticToken::new(TOKEN))).with_person_mirrors();
    let ada = people.for_person(Some(&PersonLabel::from_pseudonym(ADA).unwrap()));
    let old_shared = f.run_in(&f.shared, "run-old").await;
    let ada_mirror = f.run_in(&ada, "run-ada").await;
    assert_ne!(old_shared, ada_mirror);
    f.shared.run("run-old").unwrap().remove().await.unwrap();
    ada.run("run-ada").unwrap().remove().await.unwrap();
    // The old shared mirror has been idle for a long time, Ada's was used yesterday.
    age(&old_shared, 90 * DAY);
    age(&ada_mirror, DAY);

    let report = sweep_until_removed(&people).await;
    assert_eq!(report.removed.len(), 1, "{report:?}");
    assert!(!old_shared.exists());
    assert!(ada_mirror.exists());
    drop(f.tmp);
}

#[tokio::test]
async fn nothing_under_git_is_not_an_error() {
    let f = Fixture::new();
    let report = f.shared.sweep_idle_mirrors(TTL).await.unwrap();
    assert_eq!(report, adam_workspace::MirrorSweep::default());
}

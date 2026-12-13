//! A mirror for each person (ADR 0041, the amendment of 2026-11-24 on decision 3; issue 122): two
//! people on one repository never share a mirror, a handle with no person makes none, and a slot
//! made in one scope is never opened in another. Local bare remotes, no network.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;

use adam_error::{Classify, ErrorClass};
use adam_workspace::{PersonLabel, RepoRef, StaticToken, WorkspaceError, Workspaces};
use tempfile::TempDir;

/// Made-up pseudonyms: 43 characters of base64url.
const ADA: &str = "ada_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const BOB: &str = "bob-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
const TOKEN: &str = "ghp_FAKEtoken0123456789abcdefghijklmnop";

const ADA_RUN: &str = "run-adaaaaaa-1";
const BOB_RUN: &str = "run-bobbbbbb-2";

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .current_dir(dir)
        .args(args)
        .env(
            "GIT_CONFIG_GLOBAL",
            if cfg!(windows) { "NUL" } else { "/dev/null" },
        )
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
    _tmp: TempDir,
    root: PathBuf,
    repo: RepoRef,
    /// The deployment's handle: it keeps a mirror for each person.
    people: Workspaces,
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
        let people =
            Workspaces::new(root.clone(), Arc::new(StaticToken::new(TOKEN))).with_person_mirrors();
        Self {
            repo: RepoRef::new(remote.to_str().unwrap(), "main"),
            _tmp: tmp,
            root,
            people,
        }
    }

    fn person(&self, pseudonym: &str) -> Workspaces {
        let label = PersonLabel::from_pseudonym(pseudonym).unwrap();
        self.people.for_person(Some(&label))
    }

    fn git_dir(&self) -> PathBuf {
        self.root.join("git")
    }
}

/// Every file name and every text file under `dir`, to look for what must not be there.
fn everything_under(dir: &Path) -> String {
    let mut text = String::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&next) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            text.push_str(&path.to_string_lossy());
            text.push('\n');
            if path.is_dir() {
                stack.push(path);
            } else if let Ok(content) = std::fs::read_to_string(&path) {
                text.push_str(&content);
            }
        }
    }
    text
}

/// Ada commits on her branch and never pushes: the work that must stay hers.
async fn ada_works_unpushed(f: &Fixture) -> (PathBuf, String, String) {
    let slot = f
        .person(ADA)
        .run(ADA_RUN)
        .unwrap()
        .add_repository(&f.repo)
        .await
        .unwrap();
    let wt = slot.worktree().unwrap();
    std::fs::write(wt.path().join("secret.txt"), "ada's unpushed idea\n").unwrap();
    git(wt.path(), &["add", "-A"]);
    git(wt.path(), &["commit", "--quiet", "-m", "ada only"]);
    (
        wt.mirror().to_path_buf(),
        wt.branch().to_owned(),
        git(wt.path(), &["rev-parse", "HEAD"]),
    )
}

#[tokio::test]
async fn two_people_on_one_repository_have_two_mirrors_and_see_nothing_of_each_other() {
    let f = Fixture::new();
    let (ada_mirror, ada_branch, ada_commit) = ada_works_unpushed(&f).await;
    let bob = f
        .person(BOB)
        .run(BOB_RUN)
        .unwrap()
        .add_repository(&f.repo)
        .await
        .unwrap();
    let bob_mirror = bob.worktree().unwrap().mirror().to_path_buf();

    assert_ne!(ada_mirror, bob_mirror);
    for mirror in [&ada_mirror, &bob_mirror] {
        let relative = mirror.strip_prefix(&f.root).unwrap();
        let first = relative.components().nth(1).unwrap();
        assert!(
            first.as_os_str().to_string_lossy().starts_with("p-"),
            "{relative:?}"
        );
    }
    // Bob's mirror knows nothing of Ada's branch, her commit, her run or her worktree directory.
    let refs = git(&bob_mirror, &["for-each-ref", "--format=%(refname)"]);
    assert!(!refs.contains(&ada_branch), "{refs}");
    let probe = Command::new("git")
        .arg("--git-dir")
        .arg(&bob_mirror)
        .args(["cat-file", "-e", &ada_commit])
        .output()
        .unwrap();
    assert!(
        !probe.status.success(),
        "Ada's commit is not in Bob's mirror"
    );
    let bobs = everything_under(&bob_mirror);
    for ada_trace in [
        ADA_RUN,
        ada_branch.as_str(),
        ada_commit.as_str(),
        "ada's unpushed",
    ] {
        assert!(!bobs.contains(ada_trace), "Bob's mirror holds {ada_trace}");
    }
    let listed: Vec<String> = std::fs::read_dir(bob_mirror.join("worktrees"))
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        listed.iter().all(|name| name.starts_with(BOB_RUN)),
        "{listed:?}"
    );
    // And the other way round.
    let adas = everything_under(&ada_mirror);
    assert!(!adas.contains(BOB_RUN), "Ada's mirror holds Bob's run");
    // Neither path nor file holds a pseudonym.
    let all = everything_under(&f.git_dir());
    assert!(
        !all.contains(ADA) && !all.contains(BOB),
        "a pseudonym is on disk"
    );
}

#[tokio::test]
async fn the_same_person_finds_their_own_mirror_again() {
    let f = Fixture::new();
    let first = f
        .person(ADA)
        .run(ADA_RUN)
        .unwrap()
        .add_repository(&f.repo)
        .await
        .unwrap();
    let second = f
        .person(ADA)
        .run("run-adaaaaaa-9")
        .unwrap()
        .add_repository(&f.repo)
        .await
        .unwrap();
    assert_eq!(
        first.worktree().unwrap().mirror(),
        second.worktree().unwrap().mirror()
    );
    let found = f
        .person(ADA)
        .run(ADA_RUN)
        .unwrap()
        .slot_for(&f.repo)
        .await
        .unwrap();
    assert!(found.is_some());
}

#[tokio::test]
async fn a_handle_with_no_person_makes_no_mirror_and_never_falls_back_to_the_shared_one() {
    let f = Fixture::new();
    let nobody = f.people.for_person(None);
    let run = nobody.run(ADA_RUN).unwrap();
    for err in [
        run.add_repository(&f.repo).await.unwrap_err(),
        run.add_reference(&f.repo, "ref").await.unwrap_err(),
        nobody.default_branch(&f.repo.url).await.unwrap_err(),
        nobody.remote_is_empty(&f.repo.url).await.unwrap_err(),
        nobody.prepare(&f.repo, ADA_RUN).await.unwrap_err(),
    ] {
        assert!(matches!(err, WorkspaceError::NoPerson), "{err:?}");
        assert_eq!(err.class(), ErrorClass::Unauthenticated);
    }
    // A person who had a handle before does not keep it by being asked for with `None`.
    let still = f.person(ADA).for_person(None);
    assert!(matches!(
        still.run(BOB_RUN).unwrap().add_repository(&f.repo).await,
        Err(WorkspaceError::NoPerson)
    ));
    assert!(!f.git_dir().exists(), "no mirror directory was made");
}

#[tokio::test]
async fn a_deployment_that_does_not_verify_people_keeps_the_shared_layout() {
    let f = Fixture::new();
    let shared = Workspaces::new(f.root.clone(), Arc::new(StaticToken::new(TOKEN)));
    let first = shared
        .for_person(None)
        .run(ADA_RUN)
        .unwrap()
        .add_repository(&f.repo)
        .await
        .unwrap();
    // A pseudonym that turns up anyway chooses nothing: nobody is verified here.
    let label = PersonLabel::from_pseudonym(ADA).unwrap();
    let slot = shared
        .for_person(Some(&label))
        .run("run-other-0001")
        .unwrap()
        .add_repository(&f.repo)
        .await
        .unwrap();
    let wanted = f.root.join(f.repo.locate().unwrap().mirror_relative());
    assert_eq!(first.worktree().unwrap().mirror(), wanted);
    assert_eq!(slot.worktree().unwrap().mirror(), wanted);
}

#[tokio::test]
async fn a_pseudonym_that_is_not_43_characters_of_base64url_is_refused_and_not_repeated() {
    for bad in ["", "ada@example.com", "../../etc", &format!("{ADA}0")] {
        let err = PersonLabel::from_pseudonym(bad).unwrap_err();
        assert_eq!(err.class(), ErrorClass::Invalid);
        assert!(bad.is_empty() || !err.to_string().contains(bad), "{err}");
    }
}

#[tokio::test]
async fn an_error_in_one_persons_run_names_nothing_of_another_person() {
    let f = Fixture::new();
    let (ada_mirror, ada_branch, _) = ada_works_unpushed(&f).await;
    let ada_label = ada_mirror
        .strip_prefix(f.git_dir())
        .unwrap()
        .components()
        .next()
        .unwrap()
        .as_os_str()
        .to_string_lossy()
        .into_owned();
    // Ada's branch exists in her mirror and on no remote. Bob asks to continue it.
    let err = f
        .person(BOB)
        .run(BOB_RUN)
        .unwrap()
        .add_repository_continuing(&f.repo, &ada_branch)
        .await
        .unwrap_err();
    assert!(matches!(err, WorkspaceError::NotFound(_)), "{err:?}");
    let shown = adam_error::report(&err);
    assert!(
        !shown.contains(&ada_label) && !shown.contains(ADA_RUN),
        "{shown}"
    );
    // Nothing of Ada's was reached to find out.
    let bobs = f.git_dir().join(
        f.person(BOB)
            .run(BOB_RUN)
            .unwrap()
            .add_repository(&f.repo)
            .await
            .unwrap()
            .worktree()
            .unwrap()
            .mirror()
            .strip_prefix(f.git_dir())
            .unwrap(),
    );
    assert!(!everything_under(&bobs).contains(&ada_branch));
}

#[tokio::test]
async fn a_slot_made_in_the_shared_mirror_is_not_opened_by_a_person_and_stays_removable() {
    let f = Fixture::new();
    let shared = Workspaces::new(f.root.clone(), Arc::new(StaticToken::new(TOKEN)));
    let old = shared
        .run(ADA_RUN)
        .unwrap()
        .add_repository(&f.repo)
        .await
        .unwrap();
    let old_mirror = old.worktree().unwrap().mirror().to_path_buf();

    // The person's handle on the same run does not find it, and makes a slot of its own.
    let ada = f.person(ADA).run(ADA_RUN).unwrap();
    assert!(ada.slot_for(&f.repo).await.unwrap().is_none());
    let new = ada.add_repository(&f.repo).await.unwrap();
    assert_ne!(new.worktree().unwrap().mirror(), old_mirror);
    // The legacy single worktree of a run is not opened by another scope either.
    shared.prepare(&f.repo, "run-legacy-01").await.unwrap();
    let err = f
        .person(ADA)
        .prepare(&f.repo, "run-legacy-01")
        .await
        .unwrap_err();
    assert!(matches!(err, WorkspaceError::Conflict(_)), "{err:?}");

    // The coder's own handle removes both, each in its own mirror.
    shared.run(ADA_RUN).unwrap().remove().await.unwrap();
    assert!(
        !old_mirror
            .join("worktrees")
            .join(format!("{ADA_RUN}+{}", old.dir()))
            .exists()
    );
    assert!(
        !new.worktree()
            .unwrap()
            .mirror()
            .join("worktrees")
            .join(format!("{ADA_RUN}+{}", new.dir()))
            .exists()
    );
}

#[tokio::test]
async fn a_run_of_one_person_does_not_adopt_the_slot_of_another_in_the_same_conversation() {
    let f = Fixture::new();
    let ada = f
        .person(ADA)
        .run(ADA_RUN)
        .unwrap()
        .with_conversation(Some("thread-1"))
        .add_repository(&f.repo)
        .await
        .unwrap();
    let bob_run = f
        .person(BOB)
        .run(BOB_RUN)
        .unwrap()
        .with_conversation(Some("thread-1"));
    let bob = bob_run.add_repository(&f.repo).await.unwrap();
    assert_ne!(
        bob.worktree().unwrap().mirror(),
        ada.worktree().unwrap().mirror()
    );
    // Ada's slot is where it was.
    let adas = f.person(ADA).run(ADA_RUN).unwrap().slots().await.unwrap();
    assert_eq!(adas.len(), 1);
    assert_eq!(
        adas[0].worktree().unwrap().mirror(),
        ada.worktree().unwrap().mirror()
    );
}

#[tokio::test]
async fn a_person_run_is_removed_from_their_mirror_and_the_other_mirror_is_untouched() {
    let f = Fixture::new();
    let (ada_mirror, _, _) = ada_works_unpushed(&f).await;
    let bob = f
        .person(BOB)
        .run(BOB_RUN)
        .unwrap()
        .add_repository(&f.repo)
        .await
        .unwrap();
    let bob_mirror = bob.worktree().unwrap().mirror().to_path_buf();
    // The sweep of the coder, which has no person, reaches both mirrors.
    f.people.run(ADA_RUN).unwrap().remove().await.unwrap();
    assert_eq!(
        std::fs::read_dir(ada_mirror.join("worktrees")).map_or(0, Iterator::count),
        0
    );
    assert_eq!(
        std::fs::read_dir(bob_mirror.join("worktrees"))
            .unwrap()
            .count(),
        1
    );
}

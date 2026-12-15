//! What the person may do on a repository, asked before a clone or a push (ADR 0072, the second
//! slice): a person who may push to A but not to B gets A and is refused B **before any clone**;
//! GitHub or the lease unreachable means refuse; a run with no person is refused; the token is
//! nowhere in what the model reads.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::path::Path;
use std::sync::Arc;

use adam_coder::tools::named::{named_in, without_untrusted};
use adam_coder::tools::prepare::PrepareWorkspace;
use adam_coder::tools::publish::CommitAndPush;
use adam_llm_agent::{Tool, ToolCtx, ToolError, ToolOutput};
use adam_person::testkit::{ManualClock, StaticLeases, StaticRepos, ticket};
use adam_person::{LeaseError, PersonAccess};
use adam_runtime::CollectingSink;
use common::Fixture;
use serde_json::{Map, Value, json};

const ADA: &str = "ada_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const THREAD: &str = "4fbcd5b6-5c1e-4d57-9b1e-0a6f4a9d2c11";
const TOKEN: &str = "ghu_SENTINEL_person_token_do_not_show";
const IAT: i64 = 1_800_000_000;

struct Rig {
    fx: Fixture,
    leases: Arc<StaticLeases>,
    repos: Arc<StaticRepos>,
}

/// A fixture whose deployment asks GitHub, with Ada's assertion held.
async fn rig() -> Rig {
    let clock = ManualClock::at(IAT + 10);
    let leases = Arc::new(StaticLeases::new(TOKEN, 600, clock.clone()));
    let repos = Arc::new(StaticRepos::new(TOKEN));
    let access = Arc::new(PersonAccess::with_clock(
        leases.clone(),
        repos.clone(),
        clock,
    ));
    access.hold(ticket(ADA, THREAD, IAT + 300, "assertion.of.ada"));
    let fx = Fixture::new()
        .await
        .keeping_a_mirror_for_each_person()
        .asking_what_the_person_may_do(access);
    Rig { fx, leases, repos }
}

impl Rig {
    /// Let the person do `read` and `write` on the repository at `url`.
    fn list(&self, url: &Path, read: bool, write: bool) {
        let at = adam_workspace::RepoRef::new(url.to_string_lossy(), "HEAD")
            .locate()
            .unwrap();
        self.repos.list(&at.owner, &at.name, read, write);
    }

    fn ctx(&self, person: Option<&str>) -> ToolCtx {
        let mut context = Map::new();
        if let Some(sub) = person {
            context.insert(
                adam_a2a_runtime::CONTEXT_VERIFIED_PERSON.to_owned(),
                json!({ "sub": sub }),
            );
        }
        ToolCtx::detached("tool", "call-1", Arc::new(CollectingSink::new()))
            .with_state(self.fx.env.clone())
            .with_context(context)
    }

    async fn prepare(&self, ctx: &ToolCtx, url: &Path) -> Result<ToolOutput, ToolError> {
        let url = url.to_string_lossy().into_owned();
        let run = ctx.run_id().to_string();
        let mut notes = self.fx.env.notes.load(&run).await.unwrap();
        notes.name_repos(named_in(
            &without_untrusted(&url),
            &self.fx.env.settings.default_repo_host,
        ));
        self.fx.env.notes.save(&run, &notes).await.unwrap();
        PrepareWorkspace
            .call(ctx, json!({"repo_url": url, "base_branch": "main"}))
            .await
    }

    fn mirrors(&self) -> usize {
        fn count(dir: &Path) -> usize {
            std::fs::read_dir(dir).map_or(0, |entries| {
                entries
                    .flatten()
                    .map(|entry| {
                        let path = entry.path();
                        if path.extension().is_some_and(|ext| ext == "git") {
                            1
                        } else if path.is_dir() {
                            count(&path)
                        } else {
                            0
                        }
                    })
                    .sum()
            })
        }
        count(&self.fx.root.join("git"))
    }
}

fn said(result: &Result<ToolOutput, ToolError>) -> String {
    match result {
        Ok(out) => out.content.clone(),
        Err(e) => adam_error::report(e),
    }
}

#[tokio::test]
async fn a_person_who_can_push_to_a_but_not_b_gets_a_and_b_is_refused_before_any_clone() {
    let rig = rig().await;
    let a = rig.fx.remote.clone();
    let b = rig.fx.another_remote("b.git");
    rig.list(&a, true, true);
    rig.list(&b, false, false);
    let ctx = rig.ctx(Some(ADA));

    let opened = rig.prepare(&ctx, &a).await.unwrap();
    assert!(!opened.is_error, "{}", opened.content);
    assert_eq!(rig.mirrors(), 1);

    let refused = rig.prepare(&ctx, &b).await;
    let text = said(&refused);
    assert!(
        refused.is_err() || refused.as_ref().is_ok_and(|o| o.is_error),
        "{text}"
    );
    assert!(text.contains("may not read this repository"), "{text}");
    assert_eq!(rig.mirrors(), 1, "B was cloned: {text}");
    assert!(
        !text.contains(TOKEN) && !text.contains("SENTINEL"),
        "{text}"
    );
}

#[tokio::test]
async fn a_person_who_may_only_read_is_refused_the_push() {
    let rig = rig().await;
    rig.list(&rig.fx.remote.clone(), true, false);
    let ctx = rig.ctx(Some(ADA));
    let opened = rig.prepare(&ctx, &rig.fx.remote.clone()).await.unwrap();
    assert!(!opened.is_error, "{}", opened.content);
    let slot = common::slot_dir(&rig.fx.root, &ctx.workspace_run_id().to_string());
    std::fs::write(slot.join("change.txt"), "x\n").unwrap();

    let pushed = CommitAndPush
        .call(&ctx, json!({"message": "feat: change"}))
        .await;
    let text = said(&pushed);
    assert!(text.contains("may not write this repository"), "{text}");
    // Nothing reached the remote: it has `main` and no `agent/` branch.
    let branches = common::git(&rig.fx.remote, &["branch", "--list"]);
    assert!(!branches.contains("agent/"), "{branches}");
    assert!(!text.contains(TOKEN), "{text}");
}

#[tokio::test]
async fn a_github_that_is_stopped_means_refuse_and_nothing_is_cloned() {
    let rig = rig().await;
    let a = rig.fx.remote.clone();
    rig.list(&a, true, true);
    rig.repos.set_down(true);
    let refused = rig.prepare(&rig.ctx(Some(ADA)), &a).await;
    assert!(refused.is_err(), "{}", said(&refused));
    assert_eq!(rig.mirrors(), 0);
    assert!(!rig.fx.root.join("git").exists());
}

#[tokio::test]
async fn a_lease_that_is_refused_means_refuse_and_github_is_not_asked() {
    for error in [
        LeaseError::Refused,
        LeaseError::NotLinked,
        LeaseError::NeedsRelink,
        LeaseError::JobOver,
        LeaseError::Unavailable,
    ] {
        let rig = rig().await;
        let a = rig.fx.remote.clone();
        rig.list(&a, true, true);
        rig.leases.refuse_with(Some(error));
        let refused = rig.prepare(&rig.ctx(Some(ADA)), &a).await;
        assert!(refused.is_err(), "{error:?}: {}", said(&refused));
        assert!(rig.repos.asked().is_empty(), "{error:?}");
        assert_eq!(rig.mirrors(), 0, "{error:?}");
    }
}

#[tokio::test]
async fn a_run_with_no_person_or_another_person_is_refused() {
    let rig = rig().await;
    let a = rig.fx.remote.clone();
    rig.list(&a, true, true);
    // No facts in the context: refused, and the App's credential is not used instead.
    assert!(rig.prepare(&rig.ctx(None), &a).await.is_err());
    // A person whose assertion is not held (another process, or one that ended): refused.
    let other = "bob-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";
    assert!(rig.prepare(&rig.ctx(Some(other)), &a).await.is_err());
    assert_eq!(rig.mirrors(), 0);
    assert!(rig.leases.asked().is_empty());
}

#[tokio::test]
async fn nothing_in_a_value_the_model_reads_is_the_token_or_the_assertion() {
    let rig = rig().await;
    let a = rig.fx.remote.clone();
    let b = rig.fx.another_remote("b.git");
    rig.list(&a, true, true);
    let ctx = rig.ctx(Some(ADA));
    let mut all = vec![
        said(&rig.prepare(&ctx, &a).await),
        said(&rig.prepare(&ctx, &b).await),
    ];
    rig.repos.set_down(true);
    all.push(said(&rig.prepare(&ctx, &a).await));
    for text in all {
        for secret in [TOKEN, "assertion.of.ada", "SENTINEL"] {
            assert!(!text.contains(secret), "{text}");
        }
    }
    let _: Value = json!(null);
}

//! A mirror for each person at the tools (ADR 0041, the amendment of 2026-11-24 on decision 3;
//! issue 122): `prepare_workspace` of two verified people on one repository makes two mirrors, and
//! a run with no verified person, or with a pseudonym that cannot name a mirror, makes none.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_coder::tools::prepare::PrepareWorkspace;
use adam_error::Classify as _;
use adam_llm_agent::{Tool, ToolCtx, ToolError, ToolOutput};
use adam_runtime::CollectingSink;
use common::Fixture;
use serde_json::{Map, Value, json};

/// Made-up pseudonyms: 43 characters of base64url.
const ADA: &str = "ada_AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";
const BOB: &str = "bob-BBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBBB";

/// The context a verified message leaves in the run: `{"sub": ...}` under its protected key.
fn context_of(pseudonym: &str) -> Map<String, Value> {
    let mut context = Map::new();
    context.insert(
        adam_a2a_runtime::CONTEXT_VERIFIED_PERSON.to_owned(),
        json!({ "sub": pseudonym }),
    );
    context
}

fn ctx(fx: &Fixture, context: Map<String, Value>) -> ToolCtx {
    ToolCtx::detached("tool", "call-1", Arc::new(CollectingSink::new()))
        .with_state(fx.env.clone())
        .with_context(context)
}

async fn prepare(fx: &Fixture, ctx: &ToolCtx) -> Result<ToolOutput, ToolError> {
    // The person named the repository in their message, as the agent records before each step.
    let run = ctx.run_id().to_string();
    let mut notes = fx.env.notes.load(&run).await.unwrap();
    notes.name_repos(adam_coder::tools::named::named_in(
        &adam_coder::tools::named::without_untrusted(&fx.remote_url()),
        &fx.env.settings.default_repo_host,
    ));
    fx.env.notes.save(&run, &notes).await.unwrap();
    PrepareWorkspace
        .call(
            ctx,
            json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
        )
        .await
}

fn mirrors_on_disk(fx: &Fixture) -> Vec<String> {
    let mut found = Vec::new();
    let mut stack = vec![fx.root.join("git")];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().is_some_and(|ext| ext == "git") {
                found.push(
                    path.strip_prefix(fx.root.join("git"))
                        .unwrap()
                        .to_string_lossy()
                        .into_owned(),
                );
            } else if path.is_dir() {
                stack.push(path);
            }
        }
    }
    found.sort();
    found
}

#[tokio::test]
async fn two_verified_people_on_one_repository_get_two_mirrors() {
    let fx = Fixture::new().await.keeping_a_mirror_for_each_person();
    let ada = prepare(&fx, &ctx(&fx, context_of(ADA))).await.unwrap();
    let bob = prepare(&fx, &ctx(&fx, context_of(BOB))).await.unwrap();
    assert!(!ada.is_error, "{}", ada.content);
    assert!(!bob.is_error, "{}", bob.content);

    let found = mirrors_on_disk(&fx);
    assert_eq!(found.len(), 2, "{found:?}");
    for path in &found {
        assert!(path.starts_with("p-"), "{path}");
        // The path names the person by a label, never by the pseudonym.
        assert!(!path.contains(ADA) && !path.contains(BOB), "{path}");
    }
    let first_dirs: std::collections::BTreeSet<_> = found
        .iter()
        .map(|p| p.split(['/', '\\']).next().unwrap())
        .collect();
    assert_eq!(first_dirs.len(), 2, "two people, two directories");
    // What the model reads says nothing of the mirror's person.
    for said in [&ada.content, &bob.content] {
        assert!(
            !said.contains(ADA) && !said.contains(BOB) && !said.contains("p-"),
            "{said}"
        );
    }
}

#[tokio::test]
async fn a_run_with_no_verified_person_makes_no_mirror_and_does_not_fall_back_to_the_shared_one() {
    let fx = Fixture::new().await.keeping_a_mirror_for_each_person();
    // No facts in the context: `optional` mode and a message with no assertion.
    let err = prepare(&fx, &ctx(&fx, Map::new())).await.unwrap_err();
    assert!(matches!(err, ToolError::Permanent(_)), "{err:?}");
    // Facts that are not the facts of a verified person are no person.
    let mut odd = Map::new();
    odd.insert(
        adam_a2a_runtime::CONTEXT_VERIFIED_PERSON.to_owned(),
        json!("ada"),
    );
    assert!(prepare(&fx, &ctx(&fx, odd)).await.is_err());
    assert!(mirrors_on_disk(&fx).is_empty(), "no mirror was made");
    assert!(!fx.root.join("git").exists());
}

#[tokio::test]
async fn a_pseudonym_that_cannot_name_a_mirror_is_refused_and_not_repeated() {
    let fx = Fixture::new().await.keeping_a_mirror_for_each_person();
    for bad in ["ada@example.com", "../../../etc/passwd", "short"] {
        let err = prepare(&fx, &ctx(&fx, context_of(bad))).await.unwrap_err();
        let shown = adam_error::report(&err);
        assert!(!shown.contains(bad), "{shown}");
        assert!(mirrors_on_disk(&fx).is_empty());
        let _ = err.class();
    }
}

#[tokio::test]
async fn a_deployment_that_does_not_verify_people_ignores_a_pseudonym_in_the_context() {
    let fx = Fixture::new().await;
    let said = prepare(&fx, &ctx(&fx, context_of(ADA))).await.unwrap();
    assert!(!said.is_error, "{}", said.content);
    let found = mirrors_on_disk(&fx);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(!found[0].starts_with("p-"), "the shared layout: {found:?}");
    // And a context that is not a person's at all changes nothing either.
    let other = prepare(&fx, &ctx(&fx, Map::new())).await.unwrap();
    assert!(!other.is_error);
}

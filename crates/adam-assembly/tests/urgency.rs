//! The urgency of an agent's model calls, from its folder and the deployment (ADR 0098, slice
//! D10): the `urgency:` key is read and checked, a subagent takes its parent's, the deployment's
//! policy reaches every agent, and what the folder says never defers a person's turn.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;
use std::time::{Duration, Instant};

use adam_assembly::{AgentDef, Assembly, Error};
use adam_core::RunStatus;
use adam_llm_agent::{ToolSet, user_message};
use adam_model::{MockJobs, MockModel, Urgency, UrgencyPolicy};
use adam_runtime::{Inbound, UNATTENDED_CONTEXT_KEY};
use common::{def, instructions, manifests, runtime, spawn_worker, wait_done};
use serde_json::json;

const INSTRUCTIONS: &str = "agent/instructions.md";

fn agent(frontmatter: &str) -> AgentDef {
    def(&[(INSTRUCTIONS, &instructions(frontmatter, "Root."))])
}

fn assembly(frontmatter: &str, model: Arc<MockModel>, policy: Option<UrgencyPolicy>) -> Assembly {
    let bound = agent(frontmatter).bind(ToolSet::new()).unwrap();
    let bound = match policy {
        Some(policy) => bound.urgency_policy(policy),
        None => bound,
    };
    bound.model(model, "alias").unwrap()
}

fn firing() -> Inbound {
    Inbound::new(
        "message",
        json!({ "text": "go", "context": { UNATTENDED_CONTEXT_KEY: true } }),
    )
}

#[test]
fn the_folders_urgency_is_in_the_info_and_a_subagent_takes_its_parents() {
    let none = assembly("name: coder", Arc::new(MockModel::new()), None);
    assert_eq!(none.info()[0].urgency, None, "no key: no urgency");

    let dir = def(&[
        (
            INSTRUCTIONS,
            &instructions("name: coder\nurgency: Bulk", "Root."),
        ),
        (
            "agent/subagents/helper.md",
            "---\nname: helper\ndescription: Helps.\n---\nHelp.\n",
        ),
        (
            "agent/subagents/eager.md",
            "---\nname: eager\ndescription: Hurries.\nurgency: interactive\n---\nHurry.\n",
        ),
    ]);
    let built = dir
        .bind(ToolSet::new())
        .unwrap()
        .model(Arc::new(MockModel::new()), "alias")
        .unwrap();
    let by_name = |name: &str| {
        built
            .info()
            .iter()
            .find(|i| i.name == name)
            .unwrap()
            .urgency
    };
    assert_eq!(by_name("coder"), Some(Urgency::Bulk));
    assert_eq!(by_name("coder/helper"), Some(Urgency::Bulk), "inherited");
    assert_eq!(
        by_name("coder/eager"),
        Some(Urgency::Interactive),
        "its own"
    );
}

/// The loader refuses a word that is not one; a definition made in code is refused at `model`.
#[test]
fn a_word_that_is_not_an_urgency_is_refused_with_the_agent_named() {
    let (_dir, mut agents) = manifests(&[(INSTRUCTIONS, &instructions("name: coder", "Root."))]);
    agents[0].frontmatter.urgency = Some("whenever".into());
    let error = AgentDef::from_manifest(agents.remove(0))
        .unwrap()
        .bind(ToolSet::new())
        .unwrap()
        .model(Arc::new(MockModel::new()), "alias")
        .unwrap_err();
    assert!(
        matches!(&error, Error::InvalidUrgency { origin, word } if origin.agent == "coder" && word == "whenever"),
        "{error}"
    );
}

async fn submitted(jobs: &MockJobs) {
    let deadline = Instant::now() + Duration::from_secs(20);
    while jobs.submits().is_empty() {
        assert!(Instant::now() < deadline, "no job was submitted");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// A firing of the agent's schedule defers by default; its folder's `bulk` is served at the nearest
/// level the client has; the policy the deployment gave the assembly caps it.
#[tokio::test]
async fn a_firing_is_deferred_by_default_and_the_deployments_policy_caps_it() {
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()));
    let built = assembly("name: coder\nurgency: bulk", mock.clone(), None);
    let rt = runtime(&built);
    let worker = spawn_worker(&rt);
    rt.start("coder", firing(), Some("adam.schedule:nightly"))
        .await
        .unwrap();
    submitted(&jobs).await;
    assert_eq!(jobs.submits()[0].1.urgency, Urgency::Deferred);
    worker.stop().await;

    // The deployment's ceiling: nothing waits.
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()));
    mock.push_text("done");
    let built = assembly(
        "name: coder\nurgency: bulk",
        mock.clone(),
        Some(UrgencyPolicy {
            ceiling: Urgency::Interactive,
            ..UrgencyPolicy::default()
        }),
    );
    let rt = runtime(&built);
    let worker = spawn_worker(&rt);
    let run = rt
        .start("coder", firing(), Some("adam.schedule:nightly"))
        .await
        .unwrap();
    wait_done(&rt, run).await;
    assert!(jobs.submits().is_empty(), "the ceiling allows no job");
    assert_eq!(mock.requests()[0].urgency, Urgency::Interactive);
    worker.stop().await;
}

/// The floor: a person's turn streams, whatever the folder says and whatever the policy allows.
#[tokio::test]
async fn a_chat_turn_of_an_agent_whose_folder_says_bulk_stays_interactive() {
    let jobs = Arc::new(MockJobs::new());
    let mock = Arc::new(MockModel::new().with_jobs(jobs.clone()));
    mock.push_text("hello");
    let built = assembly("name: coder\nurgency: bulk", mock.clone(), None);
    let rt = runtime(&built);
    let worker = spawn_worker(&rt);
    let run = rt.start("coder", user_message("hi"), None).await.unwrap();
    let view = wait_done(&rt, run).await;
    assert_eq!(view.status, RunStatus::Done);
    assert_eq!(mock.requests().len(), 1);
    assert_eq!(mock.requests()[0].urgency, Urgency::Interactive);
    assert!(jobs.submits().is_empty());
    worker.stop().await;
}

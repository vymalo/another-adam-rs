//! `run_checks` reports the machine's verdict to the self-improvement memory's outcome observer
//! (ADR 0081 decision 7): a `si.check` event with whether the commands passed. The model's words
//! are not in it, and a call answered from an earlier run says nothing.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_coder::tools::checks::RunChecks;
use adam_coder::tools::named::{named_in, without_untrusted};
use adam_coder::tools::prepare::PrepareWorkspace;
use adam_llm_agent::{KeptStore, SI_CHECK_EVENT, Tool, ToolCtx, si_check_event};
use adam_runtime::CollectingSink;
use common::Fixture;
use serde_json::{Value, json};

struct Rig {
    fx: Fixture,
    ctx: ToolCtx,
}

fn ctx_of(fx: &Fixture, call: &str) -> ToolCtx {
    ToolCtx::detached("tool", call, Arc::new(CollectingSink::new()))
        .with_state(fx.env.clone())
        .with_state(Arc::new(KeptStore(fx.env.kept.clone())))
        .with_events([si_check_event()])
}

impl Rig {
    async fn new() -> Self {
        let fx = Fixture::new().await;
        let ctx = ctx_of(&fx, "call-1");
        let run = ctx.run_id().to_string();
        let mut notes = fx.env.notes.load(&run).await.unwrap();
        notes.name_repos(named_in(
            &without_untrusted(&fx.remote_url()),
            &fx.env.settings.default_repo_host,
        ));
        fx.env.notes.save(&run, &notes).await.unwrap();
        PrepareWorkspace
            .call(
                &ctx,
                json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
            )
            .await
            .unwrap();
        Self { fx, ctx }
    }

    /// The same run, another call.
    fn call(&self, call: &str) -> ToolCtx {
        ctx_of(&self.fx, call).with_root_run(self.ctx.run_id())
    }
}

/// What `run_checks` told the observer in `ctx`, as the data of each event.
fn told(ctx: &ToolCtx) -> Vec<Value> {
    ctx.emitted_events()
        .into_iter()
        .filter(|event| event.name == SI_CHECK_EVENT)
        .map(|event| event.data)
        .collect()
}

#[tokio::test]
async fn a_check_that_ran_tells_the_observer_whether_it_passed() {
    let rig = Rig::new().await;
    let pass = rig.call("pass");
    RunChecks
        .call(&pass, json!({"command": "true # pass"}))
        .await
        .unwrap();
    let data = told(&pass);
    assert_eq!(data.len(), 1, "{data:?}");
    assert_eq!(data[0]["passed"], json!(true));
    assert_eq!(data[0]["preexisting"], json!(false));
    assert_eq!(data[0]["call_id"], json!("pass"));

    let fail = rig.call("fail");
    let out = RunChecks
        .call(&fail, json!({"command": "echo it works; false # fail"}))
        .await
        .unwrap();
    assert!(out.is_error);
    let data = told(&fail);
    assert_eq!(data.len(), 1, "{data:?}");
    assert_eq!(data[0]["passed"], json!(false));
}

/// A check refused for its arguments ran nothing: no verdict.
#[tokio::test]
async fn a_refused_call_tells_nothing() {
    let rig = Rig::new().await;
    let ctx = rig.call("refused");
    let out = RunChecks.call(&ctx, json!({})).await.unwrap();
    assert!(out.is_error);
    assert!(told(&ctx).is_empty());
}

/// Without an observer the event is undeclared: the check runs as it always did.
#[tokio::test]
async fn without_an_observer_the_check_runs_as_before() {
    let rig = Rig::new().await;
    let ctx = ToolCtx::detached("tool", "bare", Arc::new(CollectingSink::new()))
        .with_state(rig.fx.env.clone())
        .with_state(Arc::new(KeptStore(rig.fx.env.kept.clone())))
        .with_root_run(rig.ctx.run_id());
    let out = RunChecks
        .call(&ctx, json!({"command": "true # bare"}))
        .await
        .unwrap();
    assert!(!out.is_error, "{}", out.content);
    assert!(told(&ctx).is_empty());
}

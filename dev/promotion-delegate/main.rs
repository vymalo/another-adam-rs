//! A sample promotion delegate (ADR 0096, slice P4): a tiny A2A server whose card declares the
//! extension `promotion/v1` and which judges the candidates of a promotion pass by a fixed rule, with
//! no model, so a test can know the answer.
//!
//! * **Approve** a candidate unless its remedy holds a risky command (`rm -rf`, `--force`,
//!   `--no-verify`, `curl | sh`); then **reject** it with the reason.
//! * An approval **suggests the lesson's text** (the amendment of 2026-11-29): the remedy as one
//!   sentence that ends in a full stop, and a rationale that counts the evidence. It echoes the
//!   candidate's root cause and audience, as the wire asks.
//! * It answers in the task it returns (no polling is needed), and a second message with the same
//!   message id gets the same task, so a retry of one pass is one task.
//!
//! ```sh
//! cargo run -p adam-memory-a2a --example promotion-delegate --locked
//! DELEGATE_LISTEN=127.0.0.1:8095 DELEGATE_TOKEN=dev-token   # the defaults
//! ```
//!
//! The token is a bearer token the caller must send (fail closed, as every adam server); the default
//! is a dummy for the dev stack. This is a sample for `cargo xtask dev e2e promotion`, not a judge to deploy.

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::Arc;

use a2a::{Artifact, Message, Part, PartContent, Task, TaskState, TaskStatus};
use adam_a2a::{
    A2aServer, AgentCardConfig, AuthConfig, BackendError, Caller, ExtensionConfig, ServerOptions,
    SkillConfig, TaskBackend, TaskEvent,
};
use adam_cell::Cell;
use adam_memory_a2a::wire::{
    Decision, MEDIA_TYPE, PROMOTION_EXTENSION, PromotionVerdicts, WireVerdict,
};
use async_trait::async_trait;
use futures::stream::BoxStream;
use secrecy::SecretString;
use serde_json::Value;

/// What makes a remedy risky to serve as a lesson.
const RISKY: [&str; 4] = ["rm -rf", "--force", "--no-verify", "| sh"];

/// A text member of a candidate.
fn text<'a>(candidate: &'a Value, member: &str) -> &'a str {
    candidate[member].as_str().unwrap_or_default()
}

/// A count of a candidate. A task's data crosses A2A as a protobuf `Struct`, which has only
/// doubles, so a count arrives as `6.0`: it is read as a number, not as a `u64`.
fn count(candidate: &Value, member: &str) -> u64 {
    candidate[member]
        .as_u64()
        .or_else(|| {
            candidate[member]
                .as_f64()
                .filter(|n| n.fract() == 0.0 && *n >= 0.0)
                .map(|n| n as u64)
        })
        .unwrap_or(0)
}

/// The sample's verdict on one candidate.
fn judge(candidate: &Value) -> WireVerdict {
    let id = text(candidate, "promotion_id").to_owned();
    let remedy = text(candidate, "remedy");
    let lowered = remedy.to_lowercase();
    if let Some(risky) = RISKY.iter().find(|word| lowered.contains(**word)) {
        return WireVerdict::new(
            id,
            Decision::Reject,
            format!("the remedy holds `{risky}`, which a lesson must not teach"),
        );
    }
    let mut remedy = remedy.trim().to_owned();
    if !remedy.ends_with(['.', '!', '?']) {
        remedy.push('.');
    }
    let mut verdict = WireVerdict::new(
        id,
        Decision::Approve,
        "the evidence is consistent and the remedy is safe",
    );
    verdict.remedy = Some(remedy);
    verdict.rationale = Some(format!(
        "Held in {} runs and {} conversations ({} successes, {} failures), judged by the sample delegate.",
        count(candidate, "runs"),
        count(candidate, "conversations"),
        count(candidate, "successes"),
        count(candidate, "failures"),
    ));
    verdict.root_cause = Some(text(candidate, "root_cause").to_owned());
    verdict.audience = Some(text(candidate, "audience").to_owned());
    verdict
}

struct Backend {
    /// The task of each message id, so a retry is one task.
    tasks: Cell<BTreeMap<String, Task>>,
}

fn done(task_id: &str, verdicts: &PromotionVerdicts) -> Result<Task, BackendError> {
    let data = serde_json::to_value(verdicts)
        .map_err(|error| BackendError::InvalidParams(format!("the answer: {error}")))?;
    Ok(Task {
        id: task_id.to_owned(),
        context_id: format!("ctx-{task_id}"),
        status: TaskStatus {
            state: TaskState::Completed,
            message: None,
            timestamp: None,
        },
        artifacts: Some(vec![Artifact {
            artifact_id: a2a::new_artifact_id(),
            name: Some("verdicts".to_owned()),
            description: None,
            parts: vec![Part::data(data).with_media_type(MEDIA_TYPE)],
            metadata: None,
            extensions: None,
        }]),
        history: None,
        metadata: None,
    })
}

#[async_trait]
impl TaskBackend for Backend {
    async fn submit(
        &self,
        caller: Caller,
        message: Message,
        _task_id: Option<String>,
        _context_id: Option<String>,
    ) -> Result<Task, BackendError> {
        if !caller
            .extensions
            .iter()
            .any(|uri| uri == PROMOTION_EXTENSION)
        {
            return Err(BackendError::InvalidParams(
                "the request does not activate promotion/v1".to_owned(),
            ));
        }
        if let Some(task) = self
            .tasks
            .read(|tasks| tasks.get(&message.message_id).cloned())
        {
            return Ok(task);
        }
        let request = message
            .parts
            .iter()
            .find_map(|part| match &part.content {
                PartContent::Data(data) => Some(data.clone()),
                _ => None,
            })
            .ok_or_else(|| BackendError::InvalidParams("no DataPart".to_owned()))?;
        if request["schema"] != "adam.promotion.request/v1" {
            return Err(BackendError::InvalidParams(
                "the request is not adam.promotion.request/v1".to_owned(),
            ));
        }
        let candidates = request["candidates"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let verdicts = candidates.iter().map(judge).collect();
        let answer = PromotionVerdicts::new(text(&request, "pass_id"), verdicts);
        let task = done(&format!("task-{}", message.message_id), &answer)?;
        self.tasks
            .with(|tasks| tasks.insert(message.message_id, task.clone()));
        Ok(task)
    }

    async fn get(&self, _caller: &Caller, task_id: &str) -> Result<Option<Task>, BackendError> {
        Ok(self
            .tasks
            .read(|tasks| tasks.values().find(|task| task.id == task_id).cloned()))
    }

    async fn cancel(&self, _caller: &Caller, task_id: &str) -> Result<Task, BackendError> {
        // Every task is complete when it is returned: there is nothing to cancel.
        Err(BackendError::NotCancelable {
            task_id: task_id.to_owned(),
            state: "completed".to_owned(),
        })
    }

    fn subscribe(
        &self,
        _caller: &Caller,
        _task_id: &str,
    ) -> BoxStream<'static, Result<TaskEvent, BackendError>> {
        Box::pin(futures::stream::once(async {
            Err(BackendError::UnsupportedOperation(
                "the sample delegate does not stream".to_owned(),
            ))
        }))
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let listen: SocketAddr = std::env::var("DELEGATE_LISTEN")
        .unwrap_or_else(|_| "127.0.0.1:8095".to_owned())
        .parse()?;
    let token = std::env::var("DELEGATE_TOKEN").unwrap_or_else(|_| "dev-token".to_owned());
    let listener = tokio::net::TcpListener::bind(listen).await?;
    let addr = listener.local_addr()?;
    let card = AgentCardConfig::new(
        "promotion-sample-delegate",
        "A sample judge of the promotion pass: a fixed rule, no model (ADR 0096)",
        format!("http://{addr}/").parse()?,
        "0.0.1",
    )
    .with_skill(SkillConfig::new(
        "judge",
        "Judge",
        "Approves or rejects the candidate lessons of a promotion pass",
    ))
    .with_extension(ExtensionConfig::promotion());
    let app = A2aServer::router_with_options(
        card,
        Arc::new(Backend {
            tasks: Cell::new(BTreeMap::new()),
        }),
        AuthConfig::BearerTokens(vec![SecretString::from(token)]),
        ServerOptions::default().with_standard(true),
    );
    println!("promotion-delegate listening on http://{addr}");
    axum::serve(listener, app).await?;
    Ok(())
}

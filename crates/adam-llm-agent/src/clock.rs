//! `current_time`: the one tool every agent has, with no setting to turn on.
//!
//! [`LlmAgentBuilder::build`](crate::LlmAgentBuilder::build) adds it after the agent's own tools
//! unless one of them is already called `current_time`: a host's own tool of that name wins. It
//! takes no arguments and answers the clock of the machine the call runs on, as a JSON object:
//! `epoch_ms` (Unix epoch milliseconds, an integer) and `utc` (RFC 3339, UTC, millisecond
//! precision, for example `2026-12-10T05:00:00.123Z`). It never touches the network or the file
//! system. Like every tool call its answer is journaled, so a replay of a run reads the time the
//! call saw and does not ask the clock again.

use adam_model::ToolSpec;
use async_trait::async_trait;
use serde_json::{Value, json};

use crate::access::ToolAccess;
use crate::tool::{Tool, ToolCtx, ToolError, ToolOutput};

/// The name of the built-in time tool: `current_time`.
pub const CURRENT_TIME_TOOL: &str = "current_time";

/// The built-in tool that answers the time. See the module's page.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct CurrentTime;

/// The answer for the instant `now`: `{"epoch_ms": ..., "utc": "..."}`.
fn answer(now: jiff::Timestamp) -> Value {
    json!({
        "epoch_ms": now.as_millisecond(),
        "utc": now.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
    })
}

#[async_trait]
impl Tool for CurrentTime {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: CURRENT_TIME_TOOL.into(),
            description: "The current time, as epoch_ms and utc (RFC 3339).".into(),
            parameters: json!({"type": "object", "properties": {}, "additionalProperties": false}),
        }
    }

    /// It reads the clock and nothing else, so it may run beside any other call.
    fn access(&self, _args: &Value) -> ToolAccess {
        ToolAccess::Independent
    }

    async fn call(&self, _ctx: &ToolCtx, _args: Value) -> Result<ToolOutput, ToolError> {
        Ok(ToolOutput::text(answer(jiff::Timestamp::now()).to_string()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use adam_runtime::NoopSink;
    use std::sync::Arc;

    #[test]
    fn the_spec_takes_no_arguments() {
        let spec = CurrentTime.spec();
        assert_eq!(spec.name, "current_time");
        assert_eq!(
            spec.parameters,
            json!({"type": "object", "properties": {}, "additionalProperties": false})
        );
    }

    #[test]
    fn the_answer_keeps_three_decimals_even_on_a_whole_second() {
        let at = jiff::Timestamp::from_millisecond(1_796_878_800_000).expect("in range");
        let value = answer(at);
        assert_eq!(value["epoch_ms"], 1_796_878_800_000_i64);
        assert_eq!(value["utc"], "2026-12-10T05:00:00.000Z");
    }

    #[tokio::test]
    #[allow(clippy::expect_used)]
    async fn a_call_answers_the_clock() {
        let ctx = ToolCtx::detached(CURRENT_TIME_TOOL, "c1", Arc::new(NoopSink));
        let before = jiff::Timestamp::now().as_millisecond();
        let out = CurrentTime.call(&ctx, json!({})).await.expect("call");
        assert!(!out.is_error);
        let value: Value = serde_json::from_str(&out.content).expect("json");
        let ms = value["epoch_ms"].as_i64().expect("integer");
        assert!((ms - before).abs() <= 1_000, "{ms} vs {before}");
        let utc: jiff::Timestamp = value["utc"]
            .as_str()
            .expect("string")
            .parse()
            .expect("rfc3339");
        assert_eq!(utc.as_millisecond(), ms);
        assert!(value["utc"].as_str().expect("string").ends_with('Z'));
    }
}

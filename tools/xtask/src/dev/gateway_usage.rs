//! `cargo xtask dev gateway-usage`: what adam reports for each model call, beside what the model gateway reports for one
//! call of the same model and effort.
//!
//! Try it on the mocks first: `docker compose --profile app up -d --wait postgres mock-openai agent`. Then, against a
//! deployment on a real gateway:
//!
//!     GATEWAY_URL=https://... GATEWAY_KEY=... MODEL=... EFFORT=high cargo xtask dev gateway-usage
//!
//! It asks the agent once, with `usage/v1` and the effort activated, and prints the report of each model call. With
//! `GATEWAY_URL` and `GATEWAY_KEY` it makes one `POST /v1/responses` of its own and prints the gateway's usage. Then it
//! says what to compare in the gateway's log. The keys go to curl on its standard input and are never printed.
//!
//! Variables: `AGENT_URL` or `AGENT_PORT` (8084), `TOKEN` (dev-token), `MODEL` (sent to the agent when its card offers it
//! under `model-pick/v1`), `EFFORT` (high; `none` is a level, `-` picks none), `TEXT`, `GATEWAY_URL`, `GATEWAY_KEY`,
//! `TIMEOUT` (180).

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::a2a::{Agent, COMPLETED, address, extension, fetch, head, message, seconds, text, uri};
use super::usage::{calls, describe};
use crate::util::{TempDir, env_or};

const COMPARE: &str = "
What to compare in the gateway's usage log:
  1. The ids of adam's calls above are in the log, one entry each.
  2. The log's tokens for a call against adam's in and out. The log's are the ones you pay.
  3. Whether the log has cached and reasoning tokens at all, and whether they are adam's. adam reports only what the
     provider sent, never an estimate.
  4. The effort above against the reasoning effort the log has for that request.";

/// What a message picks from the agent's card.
#[derive(Debug, PartialEq)]
struct Picks {
    extensions: Vec<&'static str>,
    metadata: Value,
}

/// Refuses an effort or a model the card does not offer. An agent with one model lists no `model-pick/v1`, and then
/// `model` names only the gateway's.
fn pick(card: &Value, effort: &str, model: &str) -> Result<Picks> {
    if extension(card, uri::USAGE).is_none() {
        bail!("the agent's card does not list usage/v1");
    }
    let mut picks = Picks {
        extensions: vec![uri::USAGE],
        metadata: json!({}),
    };
    let offered = |uri: &str, list: &str| -> Vec<Value> {
        let entry = extension(card, uri).map(|e| &e["params"][list]);
        entry.and_then(Value::as_array).cloned().unwrap_or_default()
    };
    if effort != "-" {
        let efforts = offered(uri::REASONING, "efforts");
        if !efforts.iter().any(|e| e == effort) {
            bail!(
                "the agent's card offers the efforts {}, not {effort} (a deployment names them with reasoningEfforts in MODEL_ALIASES_FILE)",
                json!(efforts)
            );
        }
        picks.extensions.push(uri::REASONING);
        picks.metadata[uri::REASONING] = json!({"effort": effort});
    }
    let choices = offered(uri::MODEL_PICK, "choices");
    if !model.is_empty() && !choices.is_empty() {
        if !choices.iter().any(|c| c["id"] == model) {
            let ids: Vec<_> = choices.iter().map(|c| text(&c["id"])).collect();
            bail!(
                "{model} is not one of the models the agent's card offers: {}",
                ids.join(", ")
            );
        }
        picks.extensions.push(uri::MODEL_PICK);
        picks.metadata[uri::MODEL_PICK] = json!({"model": model});
    }
    Ok(picks)
}

pub fn run() -> Result<()> {
    let effort = env_or("EFFORT", "high");
    let model = env_or("MODEL", "");
    let question = env_or("TEXT", "In one sentence: what is a durable agent?");
    let timeout = seconds("TIMEOUT", 180)?;
    let url = address("AGENT_URL", "AGENT_PORT", "8084");
    let agent = Agent::new(&url, &env_or("TOKEN", "dev-token"), timeout)?;

    let card = agent.card()?;
    if let Some(problem) = card.problem() {
        bail!("no agent card at {url} (is the agent running?): {problem}");
    }
    let picks = pick(&card.json(), &effort, &model)?;
    println!("ok   the card offers {}", picks.extensions.join(", "));

    let agent = agent.activating(&picks.extensions);
    let mut message = message("usage-check", &question);
    message["metadata"] = picks.metadata;
    let (events, problems) = agent.stream(&message)?;
    if !problems.is_empty() {
        bail!("the agent: {}", problems.join("; "));
    }
    let calls = calls(&events);
    if calls.is_empty() {
        bail!("adam reported no model call: no usage/v1 status arrived");
    }
    println!("\nadam's report, per model call:");
    for call in &calls {
        println!("  {}", describe(call));
    }
    if effort != "-" {
        if let Some(call) = calls.iter().find(|c| c["effort"] != *effort) {
            bail!(
                "a call did not name the effort {effort}: {}",
                describe(call)
            );
        }
        println!("ok   every call names the effort {effort}");
    }
    match events.last_state() {
        Some(COMPLETED) => println!("ok   the task ended {COMPLETED}"),
        state => bail!(
            "the task ended {}, so there is nothing to compare",
            state.unwrap_or("with no state")
        ),
    }

    let (gateway, key) = (env_or("GATEWAY_URL", ""), env_or("GATEWAY_KEY", ""));
    println!();
    if gateway.is_empty() || key.is_empty() {
        println!("no call to the gateway: GATEWAY_URL and GATEWAY_KEY are not both set");
    } else if model.is_empty() {
        println!("no call to the gateway: MODEL is not set");
    } else {
        let mut request = json!({"model": model, "input": [{"role": "user", "content": question}],
            "max_output_tokens": 64, "store": false});
        if effort != "-" {
            request["reasoning"] = json!({"effort": effort});
        }
        let url = format!("{}/v1/responses", gateway.trim_end_matches('/'));
        let headers = format!("Authorization: Bearer {key}\nContent-Type: application/json\n");
        let answer = fetch(
            &TempDir::new("gateway")?,
            &url,
            &headers,
            Some(&request),
            timeout,
        )?;
        if let Some(problem) = answer.problem() {
            bail!("the gateway: {problem}");
        }
        let said = gateway_usage(&answer.json())
            .with_context(|| format!("the gateway answered {}", head(&answer.body, 300)))?;
        println!("the gateway's usage for one call of {model}, effort {effort}:\n  {said}");
    }
    println!("{COMPARE}");
    Ok(())
}

/// The `usage` of a Responses answer. Without one, a call must not read as one that cost nothing.
fn gateway_usage(answer: &Value) -> Result<String> {
    let usage = &answer["usage"];
    let n = |v: &Value| {
        v.as_u64()
            .map_or("(not returned)".into(), |n| n.to_string())
    };
    if usage["input_tokens"].is_null() && usage["total_tokens"].is_null() {
        bail!("no usage block");
    }
    Ok(format!(
        "in {}  out {}  total {}  reasoning {}  cached {}",
        n(&usage["input_tokens"]),
        n(&usage["output_tokens"]),
        n(&usage["total_tokens"]),
        n(&usage["output_tokens_details"]["reasoning_tokens"]),
        n(&usage["input_tokens_details"]["cached_tokens"]),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn card() -> Value {
        json!({"capabilities": {"extensions": [
            {"uri": uri::USAGE},
            {"uri": uri::REASONING, "params": {"efforts": ["low", "high"]}},
            {"uri": uri::MODEL_PICK, "params": {"choices": [{"id": "a"}]}},
        ]}})
    }

    #[test]
    fn a_message_picks_only_what_the_card_offers() {
        let picks = pick(&card(), "high", "a").unwrap();
        assert_eq!(picks.extensions.len(), 3);
        assert_eq!(picks.metadata[uri::REASONING]["effort"], "high");
        assert_eq!(picks.metadata[uri::MODEL_PICK]["model"], "a");
        assert_eq!(pick(&card(), "-", "").unwrap().extensions, [uri::USAGE]);
        assert!(pick(&card(), "max", "").is_err());
        assert!(pick(&card(), "high", "b").is_err());
        assert!(pick(&json!({}), "-", "").is_err());
    }

    #[test]
    fn a_gateway_without_usage_is_an_error() {
        assert!(gateway_usage(&json!({"output": []})).is_err());
        let usage = json!({"usage": {"input_tokens": 3, "output_tokens": 2, "total_tokens": 5}});
        let line = gateway_usage(&usage).unwrap();
        assert_eq!(
            line,
            "in 3  out 2  total 5  reasoning (not returned)  cached (not returned)"
        );
    }
}

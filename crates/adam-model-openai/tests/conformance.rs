//! The chat-completions client against the shared wire suite (`adam-model-testkit`, ADR 0097):
//! what every `ModelClient` of adam must do, said in this wire's dialect. No network: a local
//! mock server.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::sync::Arc;

use adam_model::{DynModel, Usage};
use adam_model_openai::{OpenAiCompatible, OpenAiConfig};
use adam_model_testkit::serde_json::{Value, json};
use adam_model_testkit::{Answer, Reply, WireFixture};
use secrecy::SecretString;

struct Chat;

fn chat() -> Chat {
    Chat
}

fn usage(usage: &Usage) -> Value {
    let mut out = json!({
        "prompt_tokens": usage.input_tokens,
        "completion_tokens": usage.output_tokens,
        "total_tokens": usage.input_tokens + usage.output_tokens,
    });
    if let Some(cached) = usage.cached_input_tokens {
        out["prompt_tokens_details"] = json!({"cached_tokens": cached});
    }
    out
}

fn sse(chunks: &[Value]) -> Reply {
    let mut events: Vec<(Option<&str>, String)> =
        chunks.iter().map(|c| (None, c.to_string())).collect();
    events.push((None, "[DONE]".to_owned()));
    Reply::sse(&events)
}

impl WireFixture for Chat {
    fn client(&self, base_url: &str) -> DynModel {
        let config = OpenAiConfig::new(base_url, SecretString::from("sk-conformance"));
        Arc::new(OpenAiCompatible::new(config).unwrap())
    }

    fn endpoint_path(&self) -> &str {
        "/chat/completions"
    }

    fn completion(&self, answer: &Answer) -> Reply {
        Reply::json(&match answer {
            Answer::Text { text, usage: u, .. } => json!({
                "choices": [{"message": {"role": "assistant", "content": text}, "finish_reason": "stop"}],
                "usage": usage(u),
            }),
            Answer::ToolCall {
                id,
                name,
                arguments,
                usage: u,
            } => json!({
                "choices": [{
                    "message": {
                        "role": "assistant",
                        "content": null,
                        "tool_calls": [{
                            "id": id,
                            "type": "function",
                            "function": {"name": name, "arguments": arguments.to_string()}
                        }]
                    },
                    "finish_reason": "tool_calls"
                }],
                "usage": usage(u),
            }),
            Answer::Refusal { text, usage: u } => json!({
                "choices": [{"message": {"role": "assistant", "content": text}, "finish_reason": "content_filter"}],
                "usage": usage(u),
            }),
        })
    }

    fn stream(&self, answer: &Answer) -> Reply {
        match answer {
            Answer::Text {
                chunks, usage: u, ..
            } => {
                let mut events: Vec<Value> = chunks
                    .iter()
                    .map(|piece| json!({"choices": [{"delta": {"content": piece}}]}))
                    .collect();
                events.push(json!({"choices": [{"delta": {}, "finish_reason": "stop"}]}));
                events.push(json!({"choices": [], "usage": usage(u)}));
                sse(&events)
            }
            Answer::ToolCall {
                id,
                name,
                arguments,
                usage: u,
            } => {
                let text = arguments.to_string();
                let (head, tail) = text.split_at(text.len() / 2);
                sse(&[
                    json!({"choices": [{"delta": {"tool_calls": [{
                        "index": 0, "id": id, "type": "function",
                        "function": {"name": name, "arguments": ""}
                    }]}}]}),
                    json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"arguments": head}}]}}]}),
                    json!({"choices": [{"delta": {"tool_calls": [{"index": 0, "function": {"arguments": tail}}]}}]}),
                    json!({"choices": [{"delta": {}, "finish_reason": "tool_calls"}]}),
                    json!({"choices": [], "usage": usage(u)}),
                ])
            }
            Answer::Refusal { text, usage: u } => sse(&[
                json!({"choices": [{"delta": {"content": text}}]}),
                json!({"choices": [{"delta": {}, "finish_reason": "content_filter"}]}),
                json!({"choices": [], "usage": usage(u)}),
            ]),
        }
    }
}

adam_model_testkit::model_client_conformance!(chat);

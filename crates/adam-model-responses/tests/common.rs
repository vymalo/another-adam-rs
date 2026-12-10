//! Responses-shaped answers shared by the tests (the shapes of the API reference, *verified
//! 2026-11-29*, see the crate README).
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use adam_model::Usage;
use adam_model_testkit::serde_json::{Value, json};
use adam_model_testkit::{Answer, Reply};

pub fn usage(usage: &Usage) -> Value {
    let mut out = json!({
        "input_tokens": usage.input_tokens,
        "output_tokens": usage.output_tokens,
        "total_tokens": usage.input_tokens + usage.output_tokens,
    });
    if let Some(cached) = usage.cached_input_tokens {
        out["input_tokens_details"] = json!({"cached_tokens": cached});
    }
    if let Some(reasoning) = usage.reasoning_tokens {
        out["output_tokens_details"] = json!({"reasoning_tokens": reasoning});
    }
    if let Some(id) = &usage.billing_id {
        out["billing_id"] = json!(id);
    }
    out
}

pub fn message_item(text: &str) -> Value {
    json!({
        "id": "msg_1", "type": "message", "status": "completed", "role": "assistant",
        "content": [{"type": "output_text", "text": text, "annotations": [], "logprobs": []}]
    })
}

pub fn refusal_item(text: &str) -> Value {
    json!({
        "id": "msg_1", "type": "message", "status": "completed", "role": "assistant",
        "content": [{"type": "refusal", "refusal": text}]
    })
}

pub fn call_item(id: &str, name: &str, arguments: &Value) -> Value {
    json!({
        "id": "fc_1", "type": "function_call", "status": "completed",
        "call_id": id, "name": name, "arguments": arguments.to_string()
    })
}

pub fn reasoning_item(encrypted: &str) -> Value {
    json!({
        "id": "rs_1", "type": "reasoning", "summary": [], "encrypted_content": encrypted
    })
}

/// A response object. Every one of these is `resp_1`, and it echoes `previous_response_id` as
/// `resp_1`, as a provider does that keeps the chain: a call chained to the first answer finds
/// its id in the second.
pub fn response(status: &str, output: Vec<Value>, usage: &Usage) -> Value {
    json!({
        "id": "resp_1", "object": "response", "status": status, "error": null,
        "incomplete_details": null, "output": output, "usage": self::usage(usage),
        "previous_response_id": "resp_1",
    })
}

pub fn json_reply(output: Vec<Value>, u: &Usage) -> Reply {
    Reply::json(&response("completed", output, u))
}

/// `(event name, payload)` pairs for an SSE body; the name is the payload's `type`.
pub fn sse(events: &[Value]) -> Reply {
    let events: Vec<(Option<&str>, String)> = events
        .iter()
        .map(|e| (e["type"].as_str(), e.to_string()))
        .collect();
    Reply::sse(&events)
}

/// The events of a streamed answer whose final response is `done`: `output_item.added`, the
/// deltas, `output_item.done` per item, then the terminal event.
pub fn stream_of(items: &[(Value, Vec<Value>)], terminal: &str, done: Value) -> Reply {
    // A provider that keeps the chain says so in `response.created`, as in the final response.
    let mut created = json!({"status": "in_progress", "output": []});
    if let Some(previous) = done.get("previous_response_id") {
        created["previous_response_id"] = previous.clone();
    }
    let mut events =
        vec![json!({"type": "response.created", "response": created, "sequence_number": 0})];
    for (index, (item, deltas)) in items.iter().enumerate() {
        let mut added = item.clone();
        if added["type"] == "function_call" {
            added["arguments"] = json!("");
        }
        events.push(
            json!({"type": "response.output_item.added", "output_index": index, "item": added}),
        );
        events.extend(deltas.iter().cloned().map(|mut d| {
            d["output_index"] = json!(index);
            d
        }));
        events.push(
            json!({"type": "response.output_item.done", "output_index": index, "item": item}),
        );
    }
    events.push(json!({"type": terminal, "response": done}));
    sse(&events)
}

pub fn text_delta(piece: &str) -> Value {
    json!({"type": "response.output_text.delta", "item_id": "msg_1", "content_index": 0, "delta": piece})
}

pub fn render_completion(answer: &Answer) -> Reply {
    match answer {
        Answer::Text { text, usage, .. } => json_reply(vec![message_item(text)], usage),
        Answer::ToolCall {
            id,
            name,
            arguments,
            usage,
        } => json_reply(vec![call_item(id, name, arguments)], usage),
        Answer::Refusal { text, usage } => json_reply(vec![refusal_item(text)], usage),
    }
}

pub fn render_stream(answer: &Answer) -> Reply {
    match answer {
        Answer::Text {
            text,
            chunks,
            usage,
        } => {
            let item = message_item(text);
            let deltas = chunks.iter().map(|c| text_delta(c)).collect();
            stream_of(
                &[(item.clone(), deltas)],
                "response.completed",
                response("completed", vec![item], usage),
            )
        }
        Answer::ToolCall {
            id,
            name,
            arguments,
            usage,
        } => {
            let item = call_item(id, name, arguments);
            let text = arguments.to_string();
            let (head, tail) = text.split_at(text.len() / 2);
            let deltas = vec![
                json!({"type": "response.function_call_arguments.delta", "item_id": "fc_1", "delta": head}),
                json!({"type": "response.function_call_arguments.delta", "item_id": "fc_1", "delta": tail}),
                json!({"type": "response.function_call_arguments.done", "item_id": "fc_1", "arguments": text}),
            ];
            stream_of(
                &[(item.clone(), deltas)],
                "response.completed",
                response("completed", vec![item], usage),
            )
        }
        Answer::Refusal { text, usage } => {
            let item = refusal_item(text);
            let deltas = vec![
                json!({"type": "response.refusal.delta", "item_id": "msg_1", "content_index": 0, "delta": text}),
            ];
            stream_of(
                &[(item.clone(), deltas)],
                "response.completed",
                response("completed", vec![item], usage),
            )
        }
    }
}

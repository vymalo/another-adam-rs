//! Messages-shaped answers shared by the tests (the shapes of the API reference, *verified
//! 2026-11-29*, see the crate README).
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use adam_model::Usage;
use adam_model_testkit::serde_json::{Value, json};
use adam_model_testkit::{Answer, Reply};

/// `usage` as the API says it: `input_tokens` is only what no cache served or took.
pub fn usage(usage: &Usage) -> Value {
    let cached = usage.cached_input_tokens.unwrap_or(0);
    let written = usage.cache_write_input_tokens.unwrap_or(0);
    let mut out = json!({
        "input_tokens": usage.input_tokens - cached - written,
        "cache_read_input_tokens": cached,
        "cache_creation_input_tokens": written,
        "output_tokens": usage.output_tokens,
    });
    if let Some(id) = &usage.billing_id {
        out["billing_id"] = json!(id);
    }
    out
}

pub fn text_block(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

pub fn tool_block(id: &str, name: &str, input: &Value) -> Value {
    json!({"type": "tool_use", "id": id, "name": name, "input": input})
}

pub fn thinking_block(text: &str, signature: &str) -> Value {
    json!({"type": "thinking", "thinking": text, "signature": signature})
}

pub fn message(content: Vec<Value>, stop_reason: &str, u: &Usage) -> Value {
    json!({
        "id": "msg_1", "type": "message", "role": "assistant", "model": "test-model",
        "content": content, "stop_reason": stop_reason, "stop_sequence": null,
        "usage": usage(u),
    })
}

pub fn json_reply(content: Vec<Value>, stop_reason: &str, u: &Usage) -> Reply {
    Reply::json(&message(content, stop_reason, u))
}

/// `(event name, payload)` pairs for an SSE body; the name is the payload's `type`.
pub fn sse(events: &[Value]) -> Reply {
    let events: Vec<(Option<&str>, String)> = events
        .iter()
        .map(|e| (e["type"].as_str(), e.to_string()))
        .collect();
    Reply::sse(&events)
}

/// A streamed message: `message_start`, each block opened, its deltas, closed, then `message_delta`
/// and `message_stop`. `blocks` are the whole blocks; `deltas[i]` are the delta objects of block `i`.
pub fn stream_of(blocks: &[(Value, Vec<Value>)], stop_reason: &str, u: &Usage) -> Reply {
    let start_usage = {
        let mut v = usage(u);
        v["output_tokens"] = json!(1);
        // The gateway names the debit in the last `message_delta`, not at the start.
        v.as_object_mut().unwrap().remove("billing_id");
        v
    };
    let mut events = vec![json!({
        "type": "message_start",
        "message": {"id": "msg_1", "type": "message", "role": "assistant", "model": "test-model",
                    "content": [], "stop_reason": null, "stop_sequence": null, "usage": start_usage},
    })];
    for (index, (block, deltas)) in blocks.iter().enumerate() {
        let mut opened = block.clone();
        match block["type"].as_str() {
            Some("text") => opened["text"] = json!(""),
            Some("thinking") => {
                opened["thinking"] = json!("");
                opened["signature"] = json!("");
            }
            Some("tool_use") => opened["input"] = json!({}),
            _ => {}
        }
        events
            .push(json!({"type": "content_block_start", "index": index, "content_block": opened}));
        for delta in deltas {
            events.push(json!({"type": "content_block_delta", "index": index, "delta": delta}));
        }
        events.push(json!({"type": "content_block_stop", "index": index}));
    }
    events.push(json!({"type": "ping"}));
    let mut delta_usage = json!({"output_tokens": u.output_tokens});
    if let Some(id) = &u.billing_id {
        delta_usage["billing_id"] = json!(id);
    }
    events.push(json!({
        "type": "message_delta",
        "delta": {"stop_reason": stop_reason, "stop_sequence": null},
        "usage": delta_usage,
    }));
    events.push(json!({"type": "message_stop"}));
    sse(&events)
}

pub fn text_delta(piece: &str) -> Value {
    json!({"type": "text_delta", "text": piece})
}

pub fn input_delta(piece: &str) -> Value {
    json!({"type": "input_json_delta", "partial_json": piece})
}

pub fn render_completion(answer: &Answer) -> Reply {
    match answer {
        Answer::Text { text, usage, .. } => json_reply(vec![text_block(text)], "end_turn", usage),
        Answer::ToolCall {
            id,
            name,
            arguments,
            usage,
        } => json_reply(vec![tool_block(id, name, arguments)], "tool_use", usage),
        Answer::Refusal { text, usage } => json_reply(vec![text_block(text)], "refusal", usage),
    }
}

pub fn render_stream(answer: &Answer) -> Reply {
    match answer {
        Answer::Text {
            text,
            chunks,
            usage,
        } => stream_of(
            &[(
                text_block(text),
                chunks.iter().map(|c| text_delta(c)).collect(),
            )],
            "end_turn",
            usage,
        ),
        Answer::ToolCall {
            id,
            name,
            arguments,
            usage,
        } => {
            let text = arguments.to_string();
            let (head, tail) = text.split_at(text.len() / 2);
            stream_of(
                &[(
                    tool_block(id, name, arguments),
                    vec![input_delta(""), input_delta(head), input_delta(tail)],
                )],
                "tool_use",
                usage,
            )
        }
        Answer::Refusal { text, usage } => stream_of(
            &[(text_block(text), vec![text_delta(text)])],
            "refusal",
            usage,
        ),
    }
}

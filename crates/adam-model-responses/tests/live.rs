//! Optional test against a real Responses endpoint.
//!
//! Runs only when `ADAM_TEST_OPENAI_BASE_URL` and `ADAM_TEST_OPENAI_API_KEY` are set (and
//! optionally `ADAM_TEST_OPENAI_MODEL`, default `gpt-5-mini`, a model that reasons); otherwise it
//! passes without doing anything. One tool round trip, complete and streamed: the second request
//! carries the first turn's items (its reasoning item with `encrypted_content`, when the model
//! reasons) and the provider accepts it with `store: false`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

use std::time::Duration;

use adam_model::{
    FinishReason, Message, ModelClient, ModelDelta, ModelRequest, ToolChoice, ToolSpec,
};
use adam_model_responses::{ResponsesClient, ResponsesConfig};
use futures::TryStreamExt;
use secrecy::SecretString;
use serde_json::json;

fn live_client() -> Option<(ResponsesClient, String)> {
    let base_url = std::env::var("ADAM_TEST_OPENAI_BASE_URL").ok()?;
    let key = std::env::var("ADAM_TEST_OPENAI_API_KEY").ok()?;
    let model = std::env::var("ADAM_TEST_OPENAI_MODEL").unwrap_or_else(|_| "gpt-5-mini".into());
    let mut config = ResponsesConfig::new(base_url, SecretString::from(key));
    config.timeout = Duration::from_secs(120);
    Some((ResponsesClient::new(config).expect("client"), model))
}

fn weather_request(model: &str) -> ModelRequest {
    let mut req = ModelRequest::new(model);
    std::sync::Arc::make_mut(&mut req.messages).push(Message::user_text(
        "What is the weather in Paris? Use the tool.",
    ));
    req.tools = vec![ToolSpec {
        name: "get_weather".into(),
        description: "Get the current weather for a city".into(),
        parameters: json!({
            "type": "object",
            "properties": {"city": {"type": "string"}},
            "required": ["city"]
        }),
    }];
    req.tool_choice = ToolChoice::Required;
    req.max_output_tokens = Some(2000);
    req
}

#[tokio::test]
async fn live_tool_round_trip_replays_the_first_turns_items() {
    let Some((client, model)) = live_client() else {
        eprintln!("skipping: ADAM_TEST_OPENAI_BASE_URL / ADAM_TEST_OPENAI_API_KEY not set");
        return;
    };

    let first = client
        .complete(weather_request(&model))
        .await
        .expect("complete");
    assert_eq!(first.finish, FinishReason::ToolCalls);
    let call = first.message.tool_calls()[0].clone();
    assert_eq!(call.name, "get_weather");

    let mut second = weather_request(&model);
    second.tool_choice = ToolChoice::Auto;
    std::sync::Arc::make_mut(&mut second.messages).push(first.message.clone());
    std::sync::Arc::make_mut(&mut second.messages)
        .push(Message::tool_result(call.id, "sunny, 21 C"));
    let answer = client.complete(second.clone()).await.expect("second call");
    assert_eq!(answer.finish, FinishReason::Stop);
    assert!(!answer.message.text().is_empty());

    let deltas: Vec<ModelDelta> = client
        .stream(second)
        .await
        .expect("stream")
        .try_collect()
        .await
        .expect("deltas");
    assert!(
        matches!(deltas.last(), Some(ModelDelta::Finished(_))),
        "{deltas:?}"
    );
}

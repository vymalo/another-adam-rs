//! The coder's `questions` is wrapped twice (the access tier's gate and the redactor): the answer to a
//! set is still read by the tool that asked, through both. A wrapper that forgot to forward
//! `Tool::read_answer` would accept every answer, so this refuses one. The redactor also hides a
//! secret the model wrote into the set from the person, in the question and in every set asked again.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_coder::coder_tools;
use adam_llm_agent::{AnswerCheck, ToolCtx, ToolError};
use adam_runtime::CollectingSink;
use common::Fixture;
use serde_json::{Value, json};

fn answer(value: &str) -> Value {
    json!({"text": "x", "questionsAnswer": {"askId": "ask-call-1", "answers": [
        {"id": "budget", "value": value}]}})
}

#[tokio::test]
async fn the_answer_to_a_set_is_read_by_questions_through_the_coders_wrappers() {
    let fx = Fixture::new().await;
    let tools = coder_tools(&fx.env);
    let tool = tools
        .get("questions")
        .expect("the coder has questions")
        .clone();
    let args = json!({"questions": [{"id": "budget", "kind": "number", "prompt": "What is the budget?",
                     "min": "0", "max": "1000", "unit": "EUR"}]});
    let ctx = ToolCtx::detached("questions", "call-1", Arc::new(CollectingSink::new()))
        .with_state(fx.env.clone());
    let Err(ToolError::NeedsInput { ui: Some(ui), .. }) = tool.call(&ctx, args.clone()).await
    else {
        panic!("questions did not ask with a set");
    };
    assert_eq!(ui["askId"], "ask-call-1");
    let AnswerCheck::Refuse(refusal) =
        tool.read_answer("call-1", &args, Some(&ui), &answer("1500"))
    else {
        panic!("a budget above its most was accepted: a wrapper does not forward `read_answer`");
    };
    assert_eq!(refusal.rule, "above_max");
    assert!(
        refusal.question.contains("above_max"),
        "{}",
        refusal.question
    );
    assert_eq!(
        refusal.ui.as_ref(),
        Some(&ui),
        "the same set is asked again"
    );
    let AnswerCheck::Read(summary) = tool.read_answer("call-1", &args, Some(&ui), &answer("500"))
    else {
        panic!("a good answer is read");
    };
    assert!(summary.contains("value \"500\""), "{summary}");
}

#[tokio::test]
async fn what_a_refusal_says_never_repeats_a_secret_the_redactor_hides() {
    let fx = Fixture::new().await;
    let tools = coder_tools(&fx.env);
    let tool = tools.get("questions").expect("questions").clone();
    // The model wrote secrets into every place the person reads.
    let args = json!({
        "title": format!("Deploy with {}?", common::GITHUB_TOKEN),
        "intro": format!("Key {}", common::MODEL_KEY),
        "questions": [{"id": "budget", "kind": "number",
                       "prompt": format!("Budget for {}?", common::DB_PASSWORD),
                       "description": format!("About {}", common::DB_PASSWORD),
                       "max": "1000", "unit": "EUR"}]
    });
    let clean = |what: &str, text: &str| {
        for secret in common::SECRETS {
            assert!(!text.contains(secret), "{what} repeats {secret}: {text}");
        }
    };
    let ctx = ToolCtx::detached("questions", "call-1", Arc::new(CollectingSink::new()))
        .with_state(fx.env.clone());
    let Err(ToolError::NeedsInput {
        question,
        ui: Some(mut ui),
    }) = tool.call(&ctx, args.clone()).await
    else {
        panic!("questions did not ask with a set");
    };
    clean("the question", &question);
    clean("the set", &ui.to_string());
    assert!(
        format!("{question}{ui}").contains("[redacted: secret removed, do not reuse]"),
        "the scrub reached the set"
    );
    for _ in 0..3 {
        let AnswerCheck::Refuse(refusal) =
            tool.read_answer("call-1", &args, Some(&ui), &answer("1500"))
        else {
            panic!("a budget above its most was accepted");
        };
        clean("the question asked again", &refusal.question);
        clean(
            "the set asked again",
            &refusal.ui.as_ref().unwrap().to_string(),
        );
        ui = refusal.ui.unwrap();
    }
}

//! The `questions` tool: the set it checks and parks with, and the answer it reads.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use adam_llm_agent::{AnswerCheck, ToolCtx, ToolError, ToolOutput};
use adam_runtime::NoopSink;
use adam_ui::{Ui, ask_id, entries_of, only_choice};
use serde_json::{Value, json};

fn tool() -> adam_llm_agent::DynTool {
    Ui::embedded().tools().get("questions").cloned().unwrap()
}

async fn call(args: Value) -> Result<ToolOutput, ToolError> {
    tool()
        .call(
            &ToolCtx::detached("questions", "c1", Arc::new(NoopSink)),
            args,
        )
        .await
}

fn args() -> Value {
    json!({
        "title": "Before I book",
        "intro": "Four quick ones.",
        "questions": [
            {"id": "venue", "kind": "single", "prompt": "Which venue?", "description": "Beach or town.",
             "options": [{"id": "ilomba", "label": "Ilomba Lodge", "description": "Beach", "recommended": true},
                         {"id": "framotel", "label": "Hotel Framotel"}]},
            {"id": "acts", "kind": "multiple", "prompt": "Activities?", "required": false, "max": 2,
             "options": [{"label": "Beach clean-up"}, {"label": "Falls trip"}]},
            {"id": "day", "kind": "date", "prompt": "Which day?", "min": "2026-11-16", "max": "2026-11-27"},
            {"id": "budget", "kind": "number", "prompt": "Budget", "min": "20000", "max": "150000", "step": "5000", "unit": "XAF"},
            {"id": "notes", "kind": "text", "prompt": "Anything else?", "required": false}
        ]
    })
}

/// The set the tool parked with.
async fn parked() -> (String, Value) {
    match call(args()).await {
        Err(ToolError::NeedsInput {
            question,
            ui: Some(ui),
        }) => (question, ui),
        other => panic!("expected a question with a set, got {other:?}"),
    }
}

fn read(set: &Value, answer: Value) -> AnswerCheck {
    tool().read_answer(
        "c1",
        &json!({}),
        Some(set),
        &json!({"text": "x", "questionsAnswer": answer}),
    )
}

#[test]
fn the_tool_is_named_questions_asks_the_user_and_says_how_to_ask() {
    let tool = tool();
    let spec = tool.spec();
    assert_eq!(spec.name, "questions");
    assert!(tool.asks_user());
    assert!(spec.description.contains("ONE call"));
    assert!(
        spec.description
            .contains("Never write the options in your reply text")
    );
    assert!(spec.description.contains("`description`"));
    assert!(spec.description.contains("recommended: true"));
    assert_eq!(spec.parameters["required"], json!(["questions"]));
}

#[tokio::test]
async fn a_valid_set_parks_the_run_with_the_set_and_readable_lines() {
    let (text, set) = parked().await;
    assert_eq!(set["v"], 1);
    assert_eq!(set["askId"], ask_id("c1"));
    assert_eq!(set["askId"], "ask-c1");
    assert_eq!(set["title"], "Before I book");
    assert_eq!(
        set["questions"][1]["options"][0]["id"], "o1",
        "ids are made"
    );
    assert!(set["questions"][1].get("explore").is_none());
    assert_eq!(
        text,
        "Before I book\n\
         1. Which venue?: Ilomba Lodge (recommended), Hotel Framotel, or your own answer\n\
         2. Activities? (optional): Beach clean-up, Falls trip, or your own answer\n\
         3. Which day? (a day, YYYY-MM-DD)\n\
         4. Budget (a number, in XAF)\n\
         5. Anything else? (optional)"
    );
}

#[test]
fn the_tool_says_a_limit_goes_in_its_member() {
    let description = tool().spec().description;
    assert!(description.contains("`max: 2`"), "{description}");
    assert!(description.contains("not enforced"), "{description}");
}

#[tokio::test]
async fn a_bound_written_in_the_other_type_the_parameters_allow_is_kept() {
    // `min` and `max` are `["integer", "string"]` in the parameters: a `multiple` bound as a string and a `number` bound as a
    // number are put in the type the kind takes, so the set keeps the limit instead of being refused for it.
    let a = json!({"questions": [
        {"kind": "number", "prompt": "Hours of exercise a week?", "min": 0, "max": 40.5, "step": 1, "unit": "hours"},
        {"kind": "multiple", "prompt": "Languages you used?", "min": "1", "max": "2",
         "options": [{"label": "Python"}, {"label": "JavaScript"}, {"label": "Java"}]}
    ]});
    let Err(ToolError::NeedsInput { ui: Some(set), .. }) = call(a).await else {
        panic!("a question was expected");
    };
    let (number, multiple) = (&set["questions"][0], &set["questions"][1]);
    assert_eq!(
        (&number["min"], &number["max"], &number["step"]),
        (&json!("0"), &json!("40.5"), &json!("1"))
    );
    assert_eq!((&multiple["min"], &multiple["max"]), (&json!(1), &json!(2)));
    // What is not a bound of that type is still refused.
    let bad = json!({"questions": [{"kind": "multiple", "prompt": "q", "max": "two",
        "options": [{"label": "a"}, {"label": "b"}]}]});
    let out = call(bad).await.expect("a result");
    assert!(out.is_error, "{}", out.content);
}

#[tokio::test]
async fn an_explore_the_model_wrote_is_dropped() {
    let mut a = args();
    a["questions"][0]["options"][0]["explore"] =
        json!({"mode": "spike", "agent": "x", "brief": "y"});
    let Err(ToolError::NeedsInput { ui: Some(set), .. }) = call(a).await else {
        panic!("a question was expected");
    };
    assert!(set["questions"][0]["options"][0].get("explore").is_none());
}

#[tokio::test]
async fn a_set_that_breaks_a_rule_is_refused_to_the_model_with_the_code() {
    let mut too_many = args();
    too_many["questions"][0]["options"] = json!([{"label": "only one"}]);
    let mut long = args();
    long["questions"][0]["prompt"] = json!("x".repeat(201));
    let mut recommended = args();
    recommended["questions"][0]["options"][1]["recommended"] = json!(true);
    for (what, bad, code) in [
        ("one option", too_many, "option_count"),
        ("a long prompt", long, "bad_prompt"),
        ("two recommended", recommended, "many_recommended"),
        ("no questions", json!({"questions": []}), "question_count"),
    ] {
        let out = call(bad).await.expect("a result, not a pause");
        assert!(out.is_error, "{what}");
        assert!(out.content.contains(code), "{what}: {}", out.content);
    }
    // A member of another kind, an unknown kind and a missing prompt do not parse.
    for bad in [
        json!({"questions": [{"kind": "text", "prompt": "q", "options": [{"label": "a"}, {"label": "b"}]}]}),
        json!({"questions": [{"kind": "rank", "prompt": "q"}]}),
        json!({"questions": [{"kind": "text"}]}),
    ] {
        let out = call(bad.clone()).await.expect("a result");
        assert!(
            out.is_error && out.content.contains("unparsable"),
            "{bad}: {}",
            out.content
        );
    }
    let out = call(Value::Null).await.unwrap();
    assert!(out.is_error);
}

#[tokio::test]
async fn an_attachment_of_a_file_the_agent_did_not_upload_is_refused() {
    let mut a = args();
    a["questions"][0]["options"][0]["attachments"] = json!([{"sha256": "a".repeat(64)}]);
    let out = call(a).await.unwrap();
    assert!(
        out.is_error && out.content.contains("uploaded"),
        "{}",
        out.content
    );
}

#[tokio::test]
async fn a_good_answer_reaches_the_model_as_a_summary() {
    let (_, set) = parked().await;
    let check = read(
        &set,
        json!({"askId": "ask-c1", "answers": [
            {"id": "venue", "choices": ["ilomba"], "description": "Half the team asked."},
            {"id": "acts", "choices": ["o1"], "other": "Football"},
            {"id": "day", "value": "2026-11-20"},
            {"id": "budget", "value": "45000"},
            {"id": "notes", "skipped": true}]}),
    );
    let AnswerCheck::Read(text) = check else {
        panic!("expected a summary: {check:?}");
    };
    assert_eq!(
        text,
        "The person answered your questions (ask-c1):\n\
         - venue \"Which venue?\"\n  chose ilomba \"Ilomba Lodge\"\n  note \"Half the team asked.\"\n\
         - acts \"Activities?\"\n  chose o1 \"Beach clean-up\"\n  other \"Football\"\n\
         - day \"Which day?\"\n  value \"2026-11-20\"\n\
         - budget \"Budget\"\n  value \"45000\"\n\
         - notes \"Anything else?\"\n  skipped"
    );
    let entries = entries_of(&text, "ask-c1").unwrap();
    assert_eq!(entries.len(), 5);
    assert_eq!(only_choice(&entries[0]), None, "a note beside the choice");
    assert_eq!(entries_of(&text, "ask-other"), None, "another set's answer");
    // A missing optional question is skipped.
    let AnswerCheck::Read(text) = read(
        &set,
        json!({"askId": "ask-c1", "answers": [
            {"id": "venue", "choices": ["framotel"]},
            {"id": "day", "value": "2026-11-16"},
            {"id": "budget", "value": "20000"}]}),
    ) else {
        panic!("a summary was expected");
    };
    assert!(text.contains("- acts \"Activities?\"\n  skipped"), "{text}");
    let entries = entries_of(&text, "ask-c1").unwrap();
    assert_eq!(only_choice(&entries[0]), Some("framotel"));
}

#[tokio::test]
async fn an_answer_that_breaks_a_rule_is_asked_again_with_its_code() {
    let (_, set) = parked().await;
    let ok = |extra: Value| {
        let mut answers = vec![
            json!({"id": "venue", "choices": ["ilomba"]}),
            json!({"id": "day", "value": "2026-11-20"}),
            json!({"id": "budget", "value": "45000"}),
        ];
        answers.push(extra);
        json!({"askId": "ask-c1", "answers": answers})
    };
    for (what, answer, code) in [
        (
            "above the most",
            json!({"askId": "ask-c1", "answers": [
            {"id": "venue", "choices": ["ilomba"]}, {"id": "day", "value": "2026-11-20"},
            {"id": "budget", "value": "150001"}]}),
            "above_max",
        ),
        (
            "off the step",
            json!({"askId": "ask-c1", "answers": [
            {"id": "venue", "choices": ["ilomba"]}, {"id": "day", "value": "2026-11-20"},
            {"id": "budget", "value": "21000"}]}),
            "off_step",
        ),
        (
            "a day too early",
            json!({"askId": "ask-c1", "answers": [
            {"id": "venue", "choices": ["ilomba"]}, {"id": "day", "value": "2026-11-01"},
            {"id": "budget", "value": "45000"}]}),
            "below_min",
        ),
        (
            "a required question missing",
            json!({"askId": "ask-c1", "answers": [
            {"id": "day", "value": "2026-11-20"}, {"id": "budget", "value": "45000"}]}),
            "missing_required",
        ),
        (
            "another set",
            json!({"askId": "ask-zzz", "answers": []}),
            "not_pending",
        ),
        (
            "a choice not offered",
            ok(json!({"id": "acts", "choices": ["nope"]})),
            "not_offered",
        ),
        (
            "too many",
            ok(json!({"id": "acts", "choices": ["o1", "o2"], "other": "x"})),
            "too_many",
        ),
        (
            "a question twice",
            ok(json!({"id": "venue", "choices": ["ilomba"]})),
            "unknown_question",
        ),
        (
            "a required one skipped",
            json!({"askId": "ask-c1", "answers": [
            {"id": "venue", "skipped": true}, {"id": "day", "value": "2026-11-20"},
            {"id": "budget", "value": "45000"}]}),
            "cannot_skip",
        ),
    ] {
        let AnswerCheck::Refuse(refusal) = read(&set, answer) else {
            panic!("{what}: expected a refusal");
        };
        assert_eq!(refusal.rule, code, "{what}");
        assert!(
            refusal.question.contains(code),
            "{what}: {}",
            refusal.question
        );
        assert!(refusal.question.contains("1. Which venue?"), "{what}");
        assert_eq!(
            refusal.ui.as_ref(),
            Some(&set),
            "{what}: the same set again"
        );
    }
}

#[tokio::test]
async fn not_now_ends_the_call_and_words_are_read_as_they_are() {
    let (_, set) = parked().await;
    let AnswerCheck::Read(text) = read(&set, json!({"askId": "ask-c1", "skipped": true})) else {
        panic!("not now is read");
    };
    assert!(
        text.starts_with("The person answered your questions (ask-c1):\nThey chose Not now"),
        "{text}"
    );
    // Not now with answers beside it is no answer.
    assert!(matches!(
        read(
            &set,
            json!({"askId": "ask-c1", "skipped": true, "answers": [{"id": "day", "skipped": true}]})
        ),
        AnswerCheck::Refuse(_)
    ));
    // Words typed in the composer answer the set as words.
    let words = tool().read_answer(
        "c1",
        &json!({}),
        Some(&set),
        &json!({"text": "the beach one"}),
    );
    assert_eq!(words, AnswerCheck::Accept);
    // A set that cannot be read back is no reason to refuse the person.
    assert_eq!(
        read(&json!({"nonsense": 1}), json!({})),
        AnswerCheck::Accept
    );
}

#[tokio::test]
async fn a_file_answer_is_checked_against_the_files_of_the_message() {
    let set = json!({"v": 1, "askId": "ask-f", "questions": [
        {"id": "g", "kind": "file", "prompt": "The list", "mediaTypes": ["text/csv"]}]});
    let id = format!("file-t-{}", "a".repeat(64));
    let with = |media: &str| {
        tool().read_answer(
            "c1",
            &json!({}),
            Some(&set),
            &json!({"text": "x", "files": [{"fileId": id, "mediaType": media}],
                    "questionsAnswer": {"askId": "ask-f", "answers": [{"id": "g", "files": [id]}]}}),
        )
    };
    assert!(matches!(with("text/csv"), AnswerCheck::Read(_)));
    let AnswerCheck::Refuse(wrong) = with("image/png") else {
        panic!()
    };
    assert_eq!(wrong.rule, "wrong_type");
    let AnswerCheck::Refuse(none) = tool().read_answer(
        "c1", &json!({}), Some(&set),
        &json!({"text": "x", "questionsAnswer": {"askId": "ask-f", "answers": [{"id": "g", "files": [id]}]}}),
    ) else { panic!() };
    assert_eq!(none.rule, "file_not_in_thread");
}

/// The set the tool asks for `questions` when the person's client said `reads` about sets.
async fn asked(questions: Value, reads: Value) -> Result<ToolOutput, ToolError> {
    let context = json!({adam_a2a_runtime::CONTEXT_QUESTIONS: reads});
    let ctx = ToolCtx::detached("questions", "c1", Arc::new(NoopSink))
        .with_context(context.as_object().unwrap().clone());
    tool().call(&ctx, json!({"questions": questions})).await
}

fn two_fixes(code: &str) -> Value {
    json!([{"kind": "single", "prompt": "Which fix?", "description": "Both pass.", "options": [
        {"label": "Return early", "code": code}, {"label": "Leave it"}]}])
}

#[tokio::test]
async fn an_options_code_is_in_the_set_for_a_client_that_reads_it() {
    let code = "if a {\n    return;\n}\n";
    let Err(ToolError::NeedsInput {
        question,
        ui: Some(set),
    }) = asked(two_fixes(code), json!({"optionCode": true})).await
    else {
        panic!("expected a set");
    };
    assert_eq!(set["questions"][0]["options"][0]["code"], code);
    assert_eq!(set["questions"][0]["description"], "Both pass.");
    assert_eq!(
        question,
        "Which fix?: Return early, Leave it, or your own answer\n\
         Return early:\n    if a {\n        return;\n    }"
    );
}

#[tokio::test]
async fn an_options_code_is_in_the_questions_words_for_any_other_client() {
    let code = "let s = \"```\";";
    let Err(ToolError::NeedsInput { ui: Some(set), .. }) =
        asked(two_fixes(code), Value::Null).await
    else {
        panic!("expected a set");
    };
    assert!(set["questions"][0]["options"][0].get("code").is_none());
    assert_eq!(
        set["questions"][0]["description"],
        "Both pass.\n\nReturn early:\n\n````\nlet s = \"```\";\n````"
    );
    let out = asked(two_fixes(&"c".repeat(2048)), Value::Null)
        .await
        .unwrap();
    assert!(
        out.is_error && out.content.contains("Shorten the code"),
        "{}",
        out.content
    );
}

#[tokio::test]
async fn an_options_code_that_breaks_a_rule_is_refused_with_its_code() {
    let out = asked(two_fixes(" "), json!({"optionCode": true}))
        .await
        .unwrap();
    assert!(
        out.is_error && out.content.contains("bad_code"),
        "{}",
        out.content
    );
}

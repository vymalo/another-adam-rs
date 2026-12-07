//! Runs the shared test vectors in `tests/vectors/`. Another implementation of the checks (the Dart client, the
//! orchestrator's tests) reads the same files and must agree with every case.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeSet, HashMap, HashSet};

use adam_error::{Classify, ErrorClass};
use adam_questions::{
    AnswerCode, Answers, FileLookup, QuestionSet, SetCode, validate_answers, validate_answers_with,
};
use serde_json::Value;

fn load(name: &str) -> Vec<Value> {
    let path = format!("{}/tests/vectors/{name}", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    match serde_json::from_str(&text).unwrap_or_else(|e| panic!("{path}: {e}")) {
        Value::Array(a) => a,
        other => panic!("{path}: expected an array, got {other}"),
    }
}

fn s<'a>(v: &'a Value, key: &str) -> &'a str {
    v[key]
        .as_str()
        .unwrap_or_else(|| panic!("`{key}` missing in {}", v["name"]))
}

fn set_named(name: &str) -> QuestionSet {
    let sets = load("valid-sets.json");
    let case = sets
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("no set `{name}`"));
    serde_json::from_value(case["set"].clone()).unwrap()
}

#[test]
fn valid_sets_pass_and_round_trip() {
    for case in load("valid-sets.json") {
        let name = s(&case, "name");
        let set: QuestionSet =
            serde_json::from_value(case["set"].clone()).unwrap_or_else(|e| panic!("{name}: {e}"));
        set.validate().unwrap_or_else(|e| panic!("{name}: {e}"));
        // What the agent sends is what a client reads: nothing is lost or invented on the way.
        let back = serde_json::to_value(&set).unwrap();
        let again: QuestionSet = serde_json::from_value(back).unwrap();
        assert_eq!(set, again, "{name}");
    }
}

#[test]
fn invalid_sets_are_refused_with_their_code() {
    let mut seen = BTreeSet::new();
    for case in load("invalid-sets.json") {
        let (name, code) = (s(&case, "name"), s(&case, "code"));
        let parsed = serde_json::from_value::<QuestionSet>(case["set"].clone());
        if code == "unparsable" {
            assert!(parsed.is_err(), "{name}: the set parsed");
            seen.insert("unparsable");
            continue;
        }
        let set = parsed.unwrap_or_else(|e| panic!("{name}: {e}"));
        let err = set.validate().expect_err(name);
        assert_eq!(err.code.as_str(), code, "{name}: {err}");
        assert_eq!(
            err.question.as_deref(),
            case["question"].as_str(),
            "{name}: {err}"
        );
        assert_eq!(err.class(), ErrorClass::Invalid, "{name}");
        seen.insert(err.code.as_str());
    }
    // `attachment_not_in_thread` needs the thread, so `check_attachments` has its own test below.
    for code in SetCode::ALL
        .iter()
        .filter(|c| **c != SetCode::AttachmentNotInThread)
    {
        assert!(seen.contains(code.as_str()), "no vector for {code}");
    }
    assert!(seen.contains("unparsable"));
}

fn lookup_of(case: &Value) -> impl Fn(&str) -> FileLookup + '_ {
    let files: Vec<&str> = case["threadFiles"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let types: HashMap<&str, &str> = case["fileTypes"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(k, v)| Some((k.as_str(), v.as_str()?)))
        .collect();
    move |id| match types.get(id) {
        Some(t) => FileLookup::InThreadAs((*t).to_owned()),
        None if files.contains(&id) => FileLookup::InThread,
        None => FileLookup::NotInThread,
    }
}

#[test]
fn valid_answers_pass() {
    for case in load("valid-answers.json") {
        let name = s(&case, "name");
        let set = set_named(s(&case, "set"));
        set.validate().unwrap();
        let answers: Answers = serde_json::from_value(case["answers"].clone()).unwrap();
        validate_answers_with(&set, &answers, lookup_of(&case))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        // The two entry points agree when the file's type is not given.
        let files: Vec<String> = case["threadFiles"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect();
        validate_answers(&set, &answers, |id| files.iter().any(|f| f == id))
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        // And the answer survives its own serialisation.
        let again: Answers =
            serde_json::from_value(serde_json::to_value(&answers).unwrap()).unwrap();
        assert_eq!(answers, again, "{name}");
    }
}

#[test]
fn invalid_answers_are_refused_with_their_code_and_question() {
    let mut seen = HashSet::new();
    for case in load("invalid-answers.json") {
        let (name, code) = (s(&case, "name"), s(&case, "code"));
        let set = set_named(s(&case, "set"));
        let answers: Answers = serde_json::from_value(case["answers"].clone())
            .unwrap_or_else(|e| panic!("{name}: {e}"));
        let err = validate_answers_with(&set, &answers, lookup_of(&case)).expect_err(name);
        assert_eq!(err.code.as_str(), code, "{name}: {err}");
        assert_eq!(
            err.question.as_deref(),
            case["question"].as_str(),
            "{name}: {err}"
        );
        assert!(!err.detail.is_empty(), "{name}");
        // The 422 body of the contract: `{code, question?, detail}`, and nothing else.
        let body = serde_json::to_value(&err).unwrap();
        let keys: BTreeSet<&str> = body
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        let expected: BTreeSet<&str> = if err.question.is_some() {
            ["code", "question", "detail"].into()
        } else {
            ["code", "detail"].into()
        };
        assert_eq!(keys, expected, "{name}");
        assert_eq!(body["code"], code, "{name}");
        seen.insert(err.code);
    }
    for code in AnswerCode::ALL {
        assert!(seen.contains(&code), "no vector for {code}");
    }
}

#[test]
fn answer_codes_are_closed_and_classified() {
    for code in AnswerCode::ALL {
        let json = serde_json::to_value(code).unwrap();
        assert_eq!(json, code.as_str());
        let expected = if code == AnswerCode::NotPending {
            ErrorClass::Rejected
        } else {
            ErrorClass::Invalid
        };
        assert_eq!(code.class(), expected, "{code}");
    }
    assert_eq!(AnswerCode::ALL.len(), 18);
    for code in SetCode::ALL {
        assert_eq!(serde_json::to_value(code).unwrap(), code.as_str());
        assert_eq!(code.class(), ErrorClass::Invalid);
    }
}

#[test]
fn attachments_must_name_a_file_of_the_thread() {
    let set = set_named("kitchen");
    let known = format!("file-t1-{}", "a".repeat(64));
    set.check_attachments(|id| id == known).unwrap();
    let err = set.check_attachments(|_| false).unwrap_err();
    assert_eq!(err.code, SetCode::AttachmentNotInThread);
    assert_eq!(err.question.as_deref(), Some("venue"));
}

#[test]
fn a_size_arrives_as_a_float_in_a_data_part() {
    // The kitchen set holds `"size": 2048.0`, as A2A's protobuf Struct carries it.
    let set = set_named("kitchen");
    let size = set
        .question("venue")
        .unwrap()
        .options()
        .iter()
        .find_map(|o| o.attachments.as_ref())
        .unwrap()[0]
        .size;
    assert_eq!(size, 2048);
}

#[test]
fn the_response_schema_accepts_every_complete_answer() {
    let mut checked = 0;
    for case in load("valid-answers.json") {
        let name = s(&case, "name");
        let set = set_named(s(&case, "set"));
        let schema = set.response_schema();
        let validator =
            jsonschema::validator_for(&schema).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert!(
            validator.is_valid(&case["answers"]),
            "{name}: the schema refuses a valid answer"
        );
        checked += 1;
    }
    assert!(checked > 10);
}

#[test]
fn the_response_schema_refuses_what_it_can_express() {
    let set = set_named("kitchen");
    let validator = jsonschema::validator_for(&set.response_schema()).unwrap();
    let refused = |answers: Value| !validator.is_valid(&answers);
    // Another set, a choice nobody offered, a note over 2,000 characters, an unknown member, a skipped required question.
    assert!(refused(
        serde_json::json!({"askId": "other", "skipped": true})
    ));
    assert!(refused(
        serde_json::json!({"askId": "ask-kitchen", "answers": [{"id": "venue", "choices": ["hilton"]}]})
    ));
    assert!(refused(
        serde_json::json!({"askId": "ask-kitchen", "answers": [
        {"id": "venue", "choices": ["ilomba"], "description": "d".repeat(2001)}]})
    ));
    assert!(refused(
        serde_json::json!({"askId": "ask-kitchen", "answers": [{"id": "venue", "choices": ["ilomba"], "colour": 1}]})
    ));
    assert!(refused(
        serde_json::json!({"askId": "ask-kitchen", "answers": [{"id": "venue", "skipped": true}]})
    ));
    // A prompt becomes the entry's title and a description its description.
    let schema = set.response_schema();
    let one_of = schema["oneOf"][0]["properties"]["answers"]["items"]["oneOf"]
        .as_array()
        .unwrap();
    assert_eq!(one_of[0]["title"], "Which venue?");
    let offsite = set_named("offsite").response_schema();
    let entries = offsite["oneOf"][0]["properties"]["answers"]["items"]["oneOf"]
        .as_array()
        .unwrap();
    let budget = entries
        .iter()
        .find(|e| e["title"] == "Budget per person")
        .unwrap();
    assert_eq!(budget["description"], "Travel is not included.");
    assert_eq!(
        budget["oneOf"][0]["properties"]["description"]["maxLength"],
        2000
    );
}

#[test]
fn the_investigate_branch_exists_only_when_a_set_can_dig() {
    let digs = set_named("kitchen").response_schema()["oneOf"]
        .as_array()
        .unwrap()
        .len();
    let none = set_named("minimal").response_schema()["oneOf"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!((digs, none), (3, 2));
}

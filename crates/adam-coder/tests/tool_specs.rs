//! The specs the model sees, pinned against JSON snapshots.
//!
//! `fixtures/tool-specs/<tool>.json` holds each tool's `ToolSpec` as it was when the tools were
//! written by hand. A spec is the model's contract (and a change to it changes what a replayed run
//! would have been shown), so any difference is deliberate: review the diff, then regenerate with
//! `ADAM_UPDATE_SNAPSHOTS=1 cargo test -p adam-coder --test tool_specs`.
//!
//! One difference from the hand-written JSON is expected and normalised away: a schema derived from
//! an `Option<T>` says `"type": ["T", "null"]` where the hand-written one said `"type": "T"`.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::path::PathBuf;

use std::sync::Arc;

use adam_coder::{ToolEnv, coder_tools};
use adam_llm_agent::{BuildError, LlmAgent};
use adam_model::MockModel;
use common::Fixture;
use serde_json::{Value, json};

/// The tools in the order the model is offered them.
const TOOLS: [&str; 35] = [
    "prepare_workspace",
    "start_scratch",
    "publish_scratch",
    "request_repository",
    "create_repository",
    "run_command",
    "run",
    "start_command",
    "stop_command",
    "list_commands",
    "read_file",
    "read_files",
    "list_files",
    "find_files",
    "search_files",
    "read_output",
    "file_diagnostics",
    "find_definition",
    "find_references",
    "write_file",
    "apply_patch",
    "edit_file",
    "share_file",
    "run_checks",
    "commit_and_push",
    "open_pull_request",
    "merge_pull_request",
    "rename_repository",
    "delete_repository",
    "questions",
    "show",
    "ui_catalog",
    "plan_work",
    "plan_check",
    "plan_add",
];

fn snapshot_path(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/tool-specs")
        .join(format!("{name}.json"))
}

/// `{"type": ["string", "null"]}` becomes `{"type": "string"}`, everywhere in `schema`.
fn without_nullable(schema: &mut Value) {
    match schema {
        Value::Object(map) => {
            if let Some(Value::Array(types)) = map.get("type")
                && let [Value::String(t), Value::String(null)] = types.as_slice()
                && null == "null"
            {
                let t = t.clone();
                map.insert("type".into(), Value::String(t));
            }
            map.values_mut().for_each(without_nullable);
        }
        Value::Array(items) => items.iter_mut().for_each(without_nullable),
        _ => {}
    }
}

fn spec_json(tool: &dyn adam_llm_agent::Tool) -> Value {
    let spec = tool.spec();
    let mut value = serde_json::to_value(&spec).unwrap();
    without_nullable(&mut value["parameters"]);
    value
}

#[tokio::test]
async fn every_spec_equals_its_snapshot() {
    let fx = Fixture::new().await.offering_creation();
    let tools: Vec<_> = coder_tools(&fx.env).into_iter().collect();
    let names: Vec<String> = tools.iter().map(|t| t.spec().name).collect();
    assert_eq!(names, TOOLS, "the tools, in the order they are offered");

    let update = std::env::var_os("ADAM_UPDATE_SNAPSHOTS").is_some();
    for tool in &tools {
        let actual = spec_json(tool.as_ref());
        let name = actual["name"].as_str().unwrap().to_owned();
        let path = snapshot_path(&name);
        if update {
            let mut text = serde_json::to_string_pretty(&actual).unwrap();
            text.push('\n');
            std::fs::write(&path, text).unwrap();
            continue;
        }
        let expected: Value = serde_json::from_str(
            &std::fs::read_to_string(&path)
                .unwrap_or_else(|e| panic!("no snapshot for `{name}` at {}: {e}", path.display())),
        )
        .unwrap();
        assert_eq!(
            actual,
            expected,
            "the spec of `{name}` differs from {}",
            path.display()
        );
    }
}

/// With nobody allowed to create repositories (the default: `CREATE_REPO_OWNERS` is empty and the
/// credentials are not a GitHub App) the tool is not offered at all, so the model cannot offer a new
/// repository to the person or call the tool with an owner of its own making; everything else is
/// offered, in the same order.
#[tokio::test]
async fn create_repository_is_not_offered_when_no_owner_may_create_one() {
    let fx = Fixture::new().await;
    assert!(fx.env.settings.create_repo_owners.is_empty());
    assert!(!fx.env.settings.create_for_installed_owners);
    let names: Vec<String> = coder_tools(&fx.env)
        .into_iter()
        .map(|t| t.spec().name)
        .collect();
    let expected: Vec<&str> = TOOLS
        .into_iter()
        .filter(|name| *name != "create_repository")
        .collect();
    assert_eq!(names, expected);
    // And the same fixture with an owner offers it, in its place after `request_repository`.
    let fx = fx.offering_creation();
    let names: Vec<String> = coder_tools(&fx.env)
        .into_iter()
        .map(|t| t.spec().name)
        .collect();
    assert_eq!(names, TOOLS);
}

/// A GitHub App needs no `CREATE_REPO_OWNERS`: the accounts it is installed on are the owners, so the
/// tool is on by default for one (the process sets `create_for_installed_owners`).
#[tokio::test]
async fn create_repository_is_on_by_default_for_a_github_app() {
    let fx = Fixture::with(|settings| {
        settings.create_for_installed_owners = true;
    })
    .await;
    assert!(fx.env.settings.create_repo_owners.is_empty());
    let names: Vec<String> = coder_tools(&fx.env)
        .into_iter()
        .map(|t| t.spec().name)
        .collect();
    assert_eq!(names, TOOLS);
}

/// The set is the same at every access tier: a tool above the tier is held back from the model each
/// turn and refused when called (`tier`, `tools.rs`), never missing from the set.
#[tokio::test]
async fn every_tool_has_its_tier_and_the_new_ones_need_the_high_ones() {
    use adam_a2a::AccessTier::{Auto, Bypass};
    for name in TOOLS {
        assert!(adam_coder::tier::known(name).is_some(), "{name}");
    }
    assert_eq!(adam_coder::tier::needs("merge_pull_request"), Auto);
    assert_eq!(adam_coder::tier::needs("create_repository"), Auto);
    assert_eq!(adam_coder::tier::needs("rename_repository"), Bypass);
    assert_eq!(adam_coder::tier::needs("delete_repository"), Bypass);
}

/// The loop pages by what a tool declares (`Tool::paged`), never by an `offset` in its schema: the
/// seven tools that read in pages declare it, and no other built-in tool does.
#[tokio::test]
async fn exactly_the_seven_paged_tools_declare_that_they_page() {
    let fx = Fixture::new().await.offering_creation();
    for tool in coder_tools(&fx.env) {
        let spec = tool.spec();
        let paged = [
            "read_file",
            "list_files",
            "find_files",
            "search_files",
            "read_output",
            "file_diagnostics",
            "find_references",
        ]
        .contains(&spec.name.as_str());
        assert_eq!(tool.paged(), paged, "{}", spec.name);
        if paged {
            assert!(
                spec.parameters.pointer("/properties/offset").is_some(),
                "{}",
                spec.name
            );
        }
    }
}

/// `LANGUAGE_SERVERS=off` takes the three tools out of the set, as an owner list that names nobody
/// takes `create_repository`: the model is not offered what the deployment turned off, and the
/// others are offered in the same order.
#[tokio::test]
async fn the_three_language_server_tools_are_offered_unless_the_deployment_turns_them_off() {
    let fx = Fixture::with(|settings| settings.language_servers = false)
        .await
        .offering_creation();
    let names: Vec<String> = coder_tools(&fx.env)
        .into_iter()
        .map(|t| t.spec().name)
        .collect();
    let expected: Vec<&str> = TOOLS
        .into_iter()
        .filter(|name| !adam_coder::LANGUAGE_SERVER_TOOLS.contains(name))
        .collect();
    assert_eq!(names, expected);
    assert_eq!(
        adam_coder::LANGUAGE_SERVER_TOOLS,
        ["file_diagnostics", "find_definition", "find_references"]
    );
}

/// The three tools only look: the lowest tier allows them, a reference is read by them.
#[test]
fn the_language_server_tools_need_the_lowest_tier_and_read_a_slot() {
    use adam_a2a::AccessTier::Plan;
    use adam_coder::tools::references::{SlotUse, slot_use};
    for name in adam_coder::LANGUAGE_SERVER_TOOLS {
        assert_eq!(adam_coder::tier::known(name), Some(Plan), "{name}");
        assert_eq!(adam_coder::tier::needs(name), Plan, "{name}");
        assert_eq!(slot_use(name), Some(SlotUse::Reads), "{name}");
    }
}

#[test]
fn nullable_types_normalise_to_the_plain_type() {
    let mut schema = json!({
        "type": "object",
        "properties": {
            "a": {"type": ["string", "null"]},
            "b": {"type": "boolean"},
            "c": {"type": ["integer", "string"]}
        }
    });
    without_nullable(&mut schema);
    assert_eq!(schema["properties"]["a"]["type"], "string");
    assert_eq!(schema["properties"]["b"]["type"], "boolean");
    assert_eq!(
        schema["properties"]["c"]["type"],
        json!(["integer", "string"])
    );
}

/// Every `"type": [T, "null"]` in `schema`, as `path` (`prefix.property`).
fn nullable_properties(prefix: &str, schema: &Value, found: &mut Vec<String>) {
    let Some(properties) = schema.get("properties").and_then(Value::as_object) else {
        return;
    };
    for (name, property) in properties {
        if property["type"]
            .as_array()
            .is_some_and(|types| types.iter().any(|t| t == "null"))
        {
            found.push(format!("{prefix}.{name}"));
        }
    }
}

/// The reviewed difference between the hand-written specs and the derived ones: exactly the
/// optional arguments say `null`, and `required` (the contract with the model) is what it is.
#[tokio::test]
async fn only_the_optional_arguments_are_nullable() {
    let fx = Fixture::new().await.offering_creation();
    let mut found = Vec::new();
    for tool in coder_tools(&fx.env) {
        let spec = tool.spec();
        nullable_properties(&spec.name, &spec.parameters, &mut found);
    }
    found.sort();
    assert_eq!(
        found,
        [
            "apply_patch.repo",
            "commit_and_push.pull_request",
            "commit_and_push.repo",
            "create_repository.description",
            "create_repository.private",
            "edit_file.replace_all",
            "edit_file.repo",
            "file_diagnostics.limit",
            "file_diagnostics.offset",
            "file_diagnostics.repo",
            "file_diagnostics.wait",
            "find_definition.occurrence",
            "find_definition.repo",
            "find_definition.wait",
            "find_files.limit",
            "find_files.offset",
            "find_files.path",
            "find_files.repo",
            "find_references.include_declaration",
            "find_references.limit",
            "find_references.occurrence",
            "find_references.offset",
            "find_references.repo",
            "find_references.wait",
            "list_files.limit",
            "list_files.offset",
            "list_files.path",
            "list_files.repo",
            "merge_pull_request.delete_branch",
            "merge_pull_request.method",
            "open_pull_request.accept_red_checks",
            "open_pull_request.repo",
            "prepare_workspace.base_branch",
            "prepare_workspace.branch",
            "publish_scratch.base_branch",
            "publish_scratch.overwrite",
            "publish_scratch.path",
            "publish_scratch.scratch",
            "read_file.end_line",
            "read_file.limit",
            "read_file.offset",
            "read_file.repo",
            "read_file.start_line",
            "read_files.repo",
            "request_repository.reference",
            "run.cwd",
            "run.output",
            "run.repo",
            "run.timeout",
            "run_checks.command",
            "run_checks.commands",
            "run_checks.cwd",
            "run_checks.output",
            "run_checks.repo",
            "run_checks.timeout",
            "run_command.cwd",
            "run_command.output",
            "run_command.repo",
            "run_command.timeout",
            "search_files.include",
            "search_files.limit",
            "search_files.literal",
            "search_files.offset",
            "search_files.path",
            "search_files.repo",
            "share_file.name",
            "share_file.repo",
            "start_command.cwd",
            "start_command.repo",
            "start_command.wait",
            "start_command.wait_for",
            "start_scratch.name",
            "write_file.repo",
        ]
    );
}

/// `questions`, `request_repository`, `create_repository` and `merge_pull_request` are the coder's
/// tools that ask the person, and the redacting wrapper says so too: `adam-assembly` refuses to give
/// such a tool to a subagent (nobody could answer it).
#[tokio::test]
async fn only_the_tools_that_ask_the_person_are_marked_so() {
    let fx = Fixture::new().await.offering_creation();
    let asking: Vec<String> = coder_tools(&fx.env)
        .into_iter()
        .filter(|tool| tool.asks_user())
        .map(|tool| tool.spec().name)
        .collect();
    // `request_repository`, `create_repository` and `merge_pull_request` ask the person a question of
    // their own writing; a subagent may have none of them (it would wait for ever for an answer only
    // the coder's caller can give).
    assert_eq!(
        asking,
        [
            "request_repository",
            "create_repository",
            "merge_pull_request",
            "questions"
        ]
    );
}

/// The tools read `ToolEnv` from the agent's state, and the agent says so when it is missing.
#[tokio::test]
async fn the_tools_need_the_env_as_agent_state() {
    let fx = Fixture::new().await;
    let model = || -> adam_model::DynModel { Arc::new(MockModel::new()) };

    let without = LlmAgent::builder("coder", model(), "m")
        .tools(coder_tools(&fx.env))
        .try_build();
    assert!(
        matches!(&without, Err(BuildError::MissingState { .. })),
        "{:?}",
        without.err()
    );

    let with = LlmAgent::builder("coder", model(), "m")
        .state::<ToolEnv>(fx.env.clone())
        .tools(coder_tools(&fx.env))
        .try_build();
    assert!(with.is_ok(), "{:?}", with.err());
}

//! The coder's prompt, limits and A2A card live in `agent/instructions.md` (slice S6b of the
//! authoring layer), not in Rust. These tests pin what the files must keep producing:
//!
//! * `fixtures/agent/prompt.txt` is the **instruction snapshot**: the body of
//!   `agent/instructions.md` (everything after the front matter) with its placeholders spelled
//!   `{{max_check_cycles}}` and `{{display_name}}`. Changing the instructions on purpose means
//!   changing this file in the same commit, so the change of what the model is told is a reviewed
//!   diff (`the_prompt_equals_the_snapshot`). It began as the prompt of the Rust constant the
//!   file replaced, and #55 (the coder's name and plain words) is the first deliberate change;
//! * the limits, the tool order, the step names and what the model is sent are the ones the
//!   hand-written agent had, so a run journaled by the previous version replays;
//! * the card is `fixtures/agent/card.json` (pinned by a unit test in `app.rs`; here the
//!   assembled agent is compared with it).
//!
//! The same files can be read from a folder at startup (`ADAM_AGENT_DIR`, `AgentFiles::load`):
//! the last half of this file runs the coder on a copy of `agent/` in a temp dir, edited the way a
//! deployment would edit a mounted folder.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use adam_cell::Cell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use adam::mcp::McpPolicy;
use adam_coder::{
    AGENT_NAME, AgentFiles, AgentFilesError, Coder, CoderAgent, RuntimeOptions, agent_card,
    agent_card_from, coder_tools,
};
use adam_core::{DynStore, MemoryStore, RunId, RunStatus};
use adam_error::{Classify, ErrorClass};
use adam_llm_agent::{Limits, user_message};
use adam_mcp_testkit::TestHttpServer;
use adam_model::{
    DynModel, Message, MockModel, ModelClient, ModelDelta, ModelError, ModelRequest, ModelResponse,
    ToolCall,
};
use adam_runtime::Runtime;
use async_trait::async_trait;
// A folder here is the shipped agent without its `mcp.json` (the shipped one names the GitHub
// server's sidecar: see `common::plain_folder`); the tests of `mcp.json` write their own.
use common::{Fixture, edit_instructions, plain_folder as folder};
use futures::stream::BoxStream;
use serde_json::json;

/// The system prompt of a request without the sentence the loop appends about `after_previous`
/// (ADR 0049): the agent's own words, as the test wrote them. The sentence must be there: a request
/// at a limit above one always carries it.
fn plain(system: &Option<String>) -> Option<String> {
    system.as_ref().map(|s| {
        let note = format!("\n\n{}", adam_llm_agent::AFTER_PREVIOUS_INSTRUCTION);
        assert!(
            s.contains(&note),
            "the sentence about after_previous is not in the system prompt: {s:?}"
        );
        s.replacen(&note, "", 1)
    })
}

/// The instruction snapshot: the body of `agent/instructions.md`, with `{{max_check_cycles}}`
/// where the limit goes and `{{display_name}}` where the name goes.
const SNAPSHOT: &str = include_str!("fixtures/agent/prompt.txt");

/// The check cycles of scratch work that [`coder`] gives the agent (the shipped default).
const SCRATCH_CYCLES: u32 = 5;

/// What the shipped folder's `repository_creation` var says: the sentence for a deployment where an
/// owner may create repositories (the folded `vars.repository_creation` of `agent/instructions.md`).
const CREATION_ON: &str = "If the person has no repository for it and says you may make one (\"create a repository for it\"), use `create_repository` for an owner they name (it needs the `auto` tier): it asks them, unless they chose `bypass`, and only a yes creates it. Then `publish_scratch` to the repository it reports, as above.";

/// The section the assembly appends to the body for the skills (ADR 0044, decision 8): the catalog
/// of the folder's skills, if it has any, and the sentence that every root agent with `RunSkills`
/// gets. A pinned file, so the diff of a change to it is what a reviewer reads.
const SKILLS: &str = include_str!("fixtures/agent/skills.txt");

/// The section the assembly appends after the skills for the session tools (ADR 0054, decision 9):
/// the helpers of the shipped folder, `explorer` and `reviewer`, and what each tool does. A pinned
/// file, like [`SKILLS`].
const SESSIONS: &str = include_str!("fixtures/agent/sessions.txt");

/// What the model is sent for `cycles` and the shipped name: the body (see [`expected_body`]), the
/// skills section and the session tools' section, each appended after a blank line.
fn expected_prompt(cycles: u32) -> String {
    format!(
        "{}\n\n{}\n\n{}",
        expected_body(cycles),
        SKILLS.trim_end(),
        SESSIONS.trim_end()
    )
}

/// The body of `agent/instructions.md` for `cycles` and the shipped name: the snapshot with both
/// put in. The snapshot's final newline is dropped, as the loader drops it from every body
/// (`adam-agent-fs` trims trailing whitespace). The 30,000 characters above which the loader warns
/// count this and not the skills section.
fn expected_body(cycles: u32) -> String {
    let rendered = SNAPSHOT
        .replace("{{max_check_cycles}}", &cycles.to_string())
        .replace("{{scratch_check_cycles}}", &SCRATCH_CYCLES.to_string())
        .replace("{{repository_creation}}", CREATION_ON)
        .replace("{{display_name}}", "Adam");
    assert!(
        rendered.ends_with(".\n"),
        "the snapshot ends with one newline"
    );
    rendered.trim_end().to_owned()
}

/// ADR 0038: neither the prompt (for any limit) nor the files it is read from say anything of OpenCode,
/// and the prompt stays under the 30,000 characters above which the loader warns.
#[test]
fn the_prompt_names_no_opencode_and_stays_under_30000_chars() {
    for cycles in [1, 3, 10] {
        let prompt = expected_prompt(cycles);
        assert!(
            !prompt.to_lowercase().contains("opencode"),
            "the prompt names OpenCode"
        );
        let body = expected_body(cycles);
        assert!(
            body.chars().count() < 30_000,
            "{} characters: the loader warns above 30,000",
            body.chars().count()
        );
    }
    let files = include_str!("../agent/instructions.md");
    assert!(
        !files.to_lowercase().contains("opencode"),
        "agent/instructions.md (the card included) names OpenCode"
    );
}

/// The tools in the order the model is offered them: the coder's own, the screen's, the skill tools
/// and the six that start and follow the shipped folder's subagents.
const TOOLS: [&str; 43] = [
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
    // The two skill tools: the root always has them, so that what a run finds (the skills of a
    // repository) is a tool result and the tool list never changes (ADR 0044, decision 8).
    "load_skill",
    "read_skill_file",
    // The six that start and follow a subagent (ADR 0045): the only way to one, since no tool is
    // named after a subagent (ADR 0089 slice C4).
    "subagent_start",
    "subagent_send",
    "subagent_read",
    "subagent_edit",
    "subagent_close",
    "subagent_list",
];

/// A step of the person's activity panel says "Run the checks", never `run_checks`: every tool of
/// the coder, and the screen's three, carries a title that is not its name (the model keeps calling
/// them by name). The titles are words, so no underscore is left in them.
#[tokio::test]
async fn every_tool_of_the_coder_has_a_title_for_its_step() {
    let fx = Fixture::with(|s| {
        s.create_repo_owners = vec!["acme".to_owned()];
    })
    .await;
    let tools = coder_tools(&fx.env);
    assert_eq!(tools.len(), TOOLS.len() - 8, "the coder's and the screen's");
    let mut titles = Vec::new();
    for tool in tools.iter() {
        let name = tool.spec().name;
        let label = tool
            .step_style()
            .label
            .unwrap_or_else(|| panic!("`{name}` has no title"));
        assert!(!label.contains('_') && label != name, "{name}: {label}");
        titles.push((name, label));
    }
    let title = |name: &str| {
        titles
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, l)| l.as_str())
    };
    assert_eq!(title("edit_file"), Some("Edit a file"));
    assert_eq!(title("run_command"), Some("Run a command"));
    assert_eq!(title("run_checks"), Some("Run the checks"));
    assert_eq!(title("read_output"), Some("Read an output"));
    assert_eq!(title("start_scratch"), Some("Start a scratch project"));
    assert_eq!(title("questions"), Some("Ask you"));
    assert_eq!(title("plan_work"), Some("Write the plan"));
    assert_eq!(title("plan_check"), Some("Update the plan"));
    assert_eq!(title("plan_add"), Some("Add to the plan"));
    let mut unique: Vec<&str> = titles.iter().map(|(_, l)| l.as_str()).collect();
    unique.sort_unstable();
    unique.dedup();
    assert_eq!(unique.len(), titles.len(), "two tools share a title");
}

/// A step is drawn with a picture: every tool of the coder, and `questions` of the screen, says which
/// (`steps/v1` `icon`), by what the call does to the person's work. The table is the contract of the
/// coder's README ("A step's picture"): a tool added later must be put in it, or this test fails.
#[tokio::test]
async fn every_tool_of_the_coder_has_an_icon_for_its_step() {
    use adam_llm_agent::StepIcon::{Delete, Edit, Execute, File, Git, Read, Search, Think};
    let fx = Fixture::with(|s| {
        s.create_repo_owners = vec!["acme".to_owned()];
    })
    .await;
    let want = [
        ("read_file", Read),
        ("read_files", Read),
        ("list_files", Search),
        ("find_files", Search),
        ("search_files", Search),
        ("read_output", Read),
        ("file_diagnostics", Search),
        ("find_definition", Search),
        ("find_references", Search),
        ("write_file", Edit),
        ("edit_file", Edit),
        ("apply_patch", Edit),
        ("run_command", Execute),
        ("run", Execute),
        ("start_command", Execute),
        ("stop_command", Execute),
        ("list_commands", Execute),
        ("run_checks", Execute),
        ("prepare_workspace", Git),
        ("commit_and_push", Git),
        ("open_pull_request", Git),
        ("create_repository", Git),
        ("merge_pull_request", Git),
        ("rename_repository", Git),
        ("delete_repository", Delete),
        ("start_scratch", File),
        ("publish_scratch", Git),
        ("share_file", File),
        ("request_repository", Think),
        ("questions", Think),
        ("plan_work", Think),
        ("plan_check", Think),
        ("plan_add", Think),
    ];
    let tools = coder_tools(&fx.env);
    let icons: Vec<(String, Option<adam_llm_agent::StepIcon>)> = tools
        .iter()
        .map(|tool| (tool.spec().name, tool.step_style().icon))
        .collect();
    for (name, icon) in want {
        let found = icons.iter().find(|(n, _)| n == name);
        assert_eq!(found.map(|(_, i)| *i), Some(Some(icon)), "{name}");
    }
    // The screen's two other tools are not the coder's work and are drawn as plain tools.
    for (name, icon) in &icons {
        if !want.iter().any(|(n, _)| n == name) {
            assert!(
                matches!(name.as_str(), "show" | "ui_catalog") && icon.is_none(),
                "`{name}` has no picture in the table"
            );
        }
    }
}

async fn coder(cycles: u32) -> (Fixture, CoderAgent) {
    // A deployment that allows creating repositories: the tool is offered and the prompt describes it.
    let fx = Fixture::with(|s| {
        s.max_check_cycles = cycles;
        s.create_repo_owners = vec!["acme".to_owned()];
    })
    .await;
    let model: DynModel = Arc::new(MockModel::new());
    let agent = CoderAgent::new(model, "test-model", fx.env.clone());
    (fx, agent)
}

fn prompt_of(agent: &CoderAgent) -> &str {
    &agent.assembly().info()[0].prompt
}

/// What the rules in the tools rely on the model having been told (this used to test the
/// `instructions()` function; now it tests the prompt the agent was assembled with).
#[tokio::test]
async fn the_prompt_carries_the_rules_the_code_relies_on() {
    let (_fx, agent) = coder(3).await;
    let text = prompt_of(&agent);
    for needle in [
        "Never open a pull request while the last check run failed",
        "accept_red_checks: true",
        "questions",
        "CLAUDE.md",
        "justfile",
        "small, focused commits",
        "verification section",
        // The rule that lets a rework update the same pull request (`prepare_workspace`'s
        // `branch`, which the tool only accepts for a branch this conversation pushed).
        "`branch` set to the branch `commit_and_push` reported",
        "`open_pull_request` at the end, and it reports (and updates)",
        // Looking around is `run_command`, never a check; a missing toolchain is reported and
        // waited on; a question is answered, not turned into a coding workflow.
        "never to look around",
        "that is not a failing check",
        "toolchain is missing and what you needed it for",
        "and do not try to install it",
        "A tool that the **project** brings itself",
        "Do not start the coding workflow",
        "`base_branch` out to start from the repository's default branch",
        // The answer is announced with the thread tool when the model has it, and the prompt reads
        // the same without it (the reply that ends the turn is the answer, as before).
        "**If you have a `turn_output` tool**",
        "**the turn ends with the call**",
        "your last words are your answer,\n  as they are when you have no such tool",
    ] {
        assert!(text.contains(needle), "prompt lost: {needle}");
    }
}

/// #55: what the instructions tell the model about who it is. The needles are single lines of the
/// prompt (it is wrapped by hand), and the test that follows pins the whole text.
#[tokio::test]
async fn the_prompt_gives_the_agent_a_name_and_asks_for_plain_words() {
    let (_fx, agent) = coder(3).await;
    let text = prompt_of(&agent);
    for needle in [
        // The two persona lines the mocks read, first.
        "Your name is Adam.\nIn one sentence: I answer questions, research,",
        "and never say",
        "A greeting gets a greeting.",
        "\"list your tools\".**",
        "cannot do, and why:",
        "you can create one only where this deployment allows it",
        "Do not list the tools.",
        // A greeting is answered, not treated as a missing task.
        "so do not call a tool for it",
    ] {
        assert!(text.contains(needle), "prompt lost: {needle}\n{text}");
    }
    assert!(text.starts_with("Your name is Adam."), "{text}");
    assert!(!text.contains("{{"), "unreplaced placeholder");
    // The old instruction that made a greeting a task with something missing is gone.
    assert!(!text.contains("A greeting or a\n   vague request is not a task"));
}

/// With no owner allowed to create repositories the tool is not offered, and the prompt says there
/// is none instead of describing it: the model must not offer "a new repository" to the person
/// (a deployment's live chats showed it doing so, then calling the tool with an owner it made up).
#[tokio::test]
async fn the_prompt_says_there_is_no_repository_creation_when_none_is_allowed() {
    let fx = Fixture::new().await;
    assert!(fx.env.settings.create_repo_owners.is_empty());
    let model: DynModel = Arc::new(MockModel::new());
    let agent = CoderAgent::new(model, "test-model", fx.env.clone());
    let text = prompt_of(&agent);
    assert!(
        text.contains("Creating a repository is switched off"),
        "{text}"
    );
    assert!(text.contains("never offer \"a new repository\""), "{text}");
    assert!(
        !text.contains("create_repository"),
        "the prompt names a tool the model is not offered"
    );
    assert!(!text.contains("{{"), "unreplaced placeholder");
    assert!(
        !agent.assembly().info()[0]
            .tools
            .iter()
            .any(|t| t == "create_repository")
    );
    // Allowed, it is the folder's own sentence again, and the tool is there.
    let (_fx, agent) = coder(3).await;
    assert!(prompt_of(&agent).contains("use `create_repository` for an owner they name"));
    assert!(
        agent.assembly().info()[0]
            .tools
            .iter()
            .any(|t| t == "create_repository")
    );
}

/// ADR 0049 slice P9: the prompt asks for independent calls together, since the calls of a reply run
/// at the same time, and names only tools the coder offers.
#[tokio::test]
async fn the_prompt_asks_for_independent_calls_together() {
    let (_fx, agent) = coder(3).await;
    let text = prompt_of(&agent)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    assert!(
        text.contains(
            "Ask for independent calls together in one reply (several `read_file`, `search_files` or \
             `list_files`, a look at one file while you edit another): they may run at the same time."
        ),
        "{text}"
    );
    for tool in ["read_file", "search_files", "list_files"] {
        assert!(TOOLS.contains(&tool), "{tool}");
    }
}

/// #184: `read_files` reads 1 to 16 files in one call, and the step that discovers the checks says
/// so. Its batching sentence must name that tool, never the one-file `read_file`: the model reads
/// both sentences in the same step.
#[tokio::test]
async fn the_prompt_asks_for_read_files_for_the_reads_of_a_step() {
    let (_fx, agent) = coder(3).await;
    let text = prompt_of(&agent);
    assert!(
        text.contains("together in one `read_files`"),
        "the discovery step reads several files in one call: {text}"
    );
    assert!(
        text.contains("several `read_files` calls"),
        "the batching sentence names the tool for several files: {text}"
    );
    assert!(
        !text.contains("several `read_file` calls"),
        "the batching sentence does not send the model to the one-file tool: {text}"
    );
    assert!(TOOLS.contains(&"read_files"), "the tool is offered");
}

#[tokio::test]
async fn the_limit_is_templated_in_from_the_settings() {
    let (_fx, agent) = coder(7).await;
    let text = prompt_of(&agent);
    assert!(text.contains("at most 7 times"), "{text}");
    assert!(!text.contains("{{"), "unreplaced placeholder");
}

/// The instruction snapshot, whatever the limit, byte for byte but for its final newline (see
/// [`expected_prompt`]). A change to `agent/instructions.md` that is not in the snapshot fails
/// here, and the diff of the snapshot is what a reviewer reads.
#[tokio::test]
async fn the_prompt_equals_the_snapshot() {
    assert_eq!(
        SNAPSHOT.matches("{{max_check_cycles}}").count(),
        1,
        "one limit placeholder"
    );
    assert_eq!(
        SNAPSHOT.matches("{{scratch_check_cycles}}").count(),
        1,
        "one placeholder for the limit of scratch work"
    );
    assert!(
        SNAPSHOT.starts_with("Your name is {{display_name}}.\nIn one sentence: "),
        "the body opens with the two persona lines the mocks read"
    );
    for cycles in [1, 3, 7, 25] {
        let (_fx, agent) = coder(cycles).await;
        assert_eq!(
            prompt_of(&agent),
            expected_prompt(cycles),
            "with {cycles} check cycles"
        );
    }
}

#[tokio::test]
async fn the_assembled_agent_is_what_the_hand_written_one_was() {
    let (_fx, agent) = coder(3).await;
    let info = &agent.assembly().info()[0];
    assert_eq!(info.name, AGENT_NAME);
    assert_eq!(info.model_alias, "test-model");
    assert_eq!(info.parent, None);
    assert_eq!(
        info.tools, TOOLS,
        "the tools, in the order they are offered"
    );
    // Its two skills, both left to `load_skill`: none is preloaded.
    assert_eq!(info.skills, ["discover-checks", "pull-request-text"]);
    assert!(info.preloaded.is_empty());
    // The folder's turns and tool calls; its cap is the 128,000 fallback (no profile and no
    // window in this test).
    assert_eq!(
        info.limits,
        Limits {
            max_turns: 200,
            max_tool_calls: 400,
            max_output_tokens: 128_000,
            max_history_tokens: adam_llm_agent::DEFAULT_MAX_HISTORY_TOKENS,
        }
    );
    assert_eq!(
        agent.assembly().agents().len(),
        3,
        "the coder and its two helpers"
    );
    assert!(agent.assembly().remotes().is_empty());
}

/// ADR 0054 decision 4, amended 2026-11-28 (ANR-1390): the coder adds the thread-tools source,
/// which declares the contract tools it knows by name and the shape `*__*` of the tools it relays
/// from a server a person attached. Its helpers' sets are therefore **complete**, so a `tools`
/// entry that selects nothing is refused with the list (the shape among the names) and one naming a
/// relayed server's tools is admitted. This is the check ANR-1319 could not turn on for this agent.
#[tokio::test]
async fn the_helpers_bounds_are_complete_and_admit_a_relayed_servers_tools() {
    let (_fx, agent) = coder(3).await;
    let all = agent.assembly().session_bounds();
    assert_eq!(all.len(), 2, "the coder's two helpers: {all:?}");
    let asked = |value| adam_runtime::SessionConfig::from_value(value).expect("a config");
    for (name, bound) in all {
        assert!(
            bound.tools_complete,
            "{name}: every source declares its tools: {bound:?}"
        );
        assert!(
            bound
                .tools
                .iter()
                .any(|tool| tool.as_str() == adam_ui::RELAYED_SHAPE),
            "{name}: the shape of a relayed tool is declared: {bound:?}"
        );
        let why = bound
            .admit(asked(json!({"tools": ["a_typo"]})))
            .expect_err("an allow entry selecting nothing");
        assert_eq!(why.option(), Some("tools"), "{name}");
        assert!(
            why.message()
                .contains("matches none of the names this agent declares:"),
            "{name}: {why}"
        );
        assert!(
            why.message().contains(adam_ui::RELAYED_SHAPE),
            "{name}: the shape is listed as itself: {why}"
        );
        assert!(
            bound.admit(asked(json!({"tools": ["github__*"]}))).is_ok(),
            "{name}: a relayed server's tools are what the shape declares"
        );
        assert!(
            bound
                .admit(asked(json!({"tools": ["github__search"]})))
                .is_ok(),
            "{name}: a relayed tool's name too"
        );
    }
}

#[tokio::test]
async fn a_model_alias_the_assembly_refuses_is_an_error_not_a_panic_for_try_new() {
    let fx = Fixture::new().await;
    let model = || -> DynModel { Arc::new(MockModel::new()) };
    for alias in ["", "two words"] {
        let err = CoderAgent::try_new(model(), alias, fx.env.clone())
            .err()
            .unwrap_or_else(|| panic!("alias {alias:?} was accepted"));
        assert!(
            matches!(*err, adam::AssemblyError::ModelAlias { .. }),
            "{err}"
        );
    }
}

/// The assembled agent's card and the one a control plane serves (`agent_card`, which has no
/// assembly) are the same.
#[tokio::test]
async fn the_assemblys_card_is_the_card_a_control_plane_serves() {
    let (_fx, agent) = coder(3).await;
    let url: url::Url = "https://agents.example.com/coder/".parse().unwrap();
    // The assembly knows nothing of the screen, of steps or of streaming: the card of the process
    // adds the extensions the screen's tools need, `steps/v1`, `text-stream/v1`, `usage/v1` and
    // `access-tier/v1`.
    let assembled = adam_ui::with_card_extensions(
        agent
            .assembly()
            .card(url.clone(), adam_coder::build_version())
            .unwrap(),
    )
    .with_extension(adam_a2a::ExtensionConfig::steps())
    .with_extension(adam_a2a::ExtensionConfig::text_stream())
    .with_extension(adam_a2a::ExtensionConfig::usage())
    .with_extension(adam_a2a::ExtensionConfig::access_tier(
        &adam_coder::tier::honoured(),
    ))
    .with_extension(adam_a2a::ExtensionConfig::build(
        adam_coder::BUILD_REVISION,
        AgentFiles::Embedded.describe().digest,
    ));
    assert_eq!(format!("{assembled:?}"), format!("{:?}", agent_card(&url)));
}

/// A run through a runtime: what the model is sent (the prompt, the tools, the limits) and what
/// the journal records (the step names, which a replay checks).
#[tokio::test]
async fn a_run_sends_the_old_request_and_journals_the_old_step_names() {
    let fx = Fixture::new().await.offering_creation();
    let mock = Arc::new(MockModel::new());
    // No workspace yet: the tool answers with an error result and has no effect.
    mock.push_tool_calls(vec![ToolCall {
        id: "call-1".into(),
        name: "run_checks".into(),
        arguments: json!({"command": "true"}),
        ..Default::default()
    }]);
    mock.push_text("There is nothing to do.");
    let model: DynModel = mock.clone();
    let agent = CoderAgent::new(model, "test-model", fx.env.clone());

    let store: DynStore = Arc::new(MemoryStore::new());
    let rt = Runtime::builder(store.clone())
        .agent(agent)
        .poll_interval(Duration::from_millis(20))
        .build();
    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
    let worker = {
        let rt = rt.clone();
        tokio::spawn(async move {
            rt.run_worker(async {
                let _ = rx.await;
            })
            .await
        })
    };
    let run = rt
        .start(AGENT_NAME, user_message("fix it"), None)
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let view = rt.view(run).await.unwrap().expect("run exists");
        match view.status {
            // The model stopped with a reply that asks nothing, with no repository work behind
            // it: the turn is over and the task is complete (it used to wait for the person).
            RunStatus::Done => break,
            RunStatus::Failed => panic!("the run failed: {view:#?}"),
            _ => {}
        }
        assert!(Instant::now() < deadline, "timed out: {view:#?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let _ = stop.send(());
    worker.await.unwrap().unwrap();

    let requests = mock.requests();
    assert_eq!(requests.len(), 2);
    let first = &requests[0];
    assert_eq!(first.model, "test-model");
    assert_eq!(
        plain(&first.system).as_deref(),
        Some(expected_prompt(3).as_str())
    );
    assert_eq!(first.max_output_tokens, Some(128_000));
    // No message named a tier, so the run works under the default, `auto`: the two tools that need
    // `bypass` stay in the array (it is the run's, never edited, ADR 0097) and are left out of what
    // the model may call. Every other tool is allowed, in the same order.
    let names: Vec<&str> = first.tools.iter().map(|t| t.name.as_str()).collect();
    // The coder's tools, then the built-in `current_time` every agent has.
    let mut shown = TOOLS.to_vec();
    shown.push("current_time");
    assert_eq!(names, shown);
    let expected: Vec<String> = shown
        .into_iter()
        .filter(|name| !matches!(*name, "rename_repository" | "delete_repository"))
        .map(str::to_owned)
        .collect();
    assert_eq!(first.tool_choice, adam_model::ToolChoice::Allowed(expected));

    let journal = store.journal_list(run).await.unwrap();
    let steps: Vec<&str> = journal.iter().map(|e| e.name.as_str()).collect();
    assert_eq!(steps, ["model:0", "tool:call-1", "model:1"]);
    assert!(journal.iter().all(|e| e.ok));
}

// ------------------------------------------------------------------ run-time folders

fn files_of(folder: &tempfile::TempDir) -> AgentFiles {
    AgentFiles::load(Some(folder.path())).expect("the folder loads")
}

/// The coder assembled from `files`, as the sync path does it: no server of an `mcp.json` is
/// connected, so the agent has the coder's tools and no MCP ones (the embedded copy names the
/// GitHub server, and a definition that names servers and was not given tools is refused:
/// `an_mcp_json_that_was_not_connected_is_refused_at_assembly`).
fn coder_from(files: &AgentFiles, fx: &Fixture, mock: &Arc<MockModel>) -> CoderAgent {
    let model: DynModel = mock.clone();
    let tools = coder_tools(&fx.env);
    let def = files
        .def()
        .expect("the files make a definition")
        .mcp_tools(AGENT_NAME, adam_llm_agent::ToolSet::new());
    CoderAgent::try_from_def(def, model, "test-model", fx.env.clone(), tools)
        .expect("the files assemble")
}

/// The window guidance, exercised end to end: with the window tools offered, a run that says a page
/// works **opens it and looks first**, and the two calls reach the loop in that order. In a
/// deployment the tools come from the orchestrator (windows slice 9); here they are two fakes,
/// because what this proves is that the coder's tool set carries them and the loop runs them.
#[tokio::test]
async fn a_run_that_claims_a_page_works_opens_and_looks_at_it_first() {
    use adam_cell::Cell;
    use adam_llm_agent::FnTool;
    use std::sync::Arc as StdArc;

    let fx = Fixture::with(|s| s.max_check_cycles = 3).await;
    let mock = StdArc::new(MockModel::new());
    let seen: StdArc<Cell<Vec<String>>> = StdArc::default();

    let window = |name: &'static str| {
        let seen = seen.clone();
        FnTool::raw(
            name,
            format!("The window tool `{name}` (served by the orchestrator in a deployment)."),
            json!({"type": "object", "properties": {}}),
            move |_ctx, _args| {
                let seen = seen.clone();
                async move {
                    seen.with(|state| state.push(name.to_owned()));
                    format!("{name}: ok")
                }
            },
        )
    };
    let tools: Vec<adam_llm_agent::DynTool> = coder_tools(&fx.env)
        .tool(window("window__open"))
        .tool(window("window__look"))
        .into_iter()
        .collect();

    mock.push_tool_calls(vec![common::call(
        "w1",
        "window__open",
        json!({"url": "http://127.0.0.1:3000/"}),
    )])
    .push_tool_calls(vec![common::call("w2", "window__look", json!({}))])
    .push_text("The page renders and the form submits.");

    let model: DynModel = mock.clone();
    let agent = CoderAgent::with_tools(model, "test-model", fx.env.clone(), tools);
    let coder = Coder::new(StdArc::new(MemoryStore::new()), agent, &options());
    run_to_a_stop(&coder, "Build the page and tell me it works.").await;
    assert_eq!(
        seen.get(),
        vec!["window__open".to_owned(), "window__look".to_owned()],
        "the run opens the window and looks before it answers"
    );
}

/// Start a run on `coder` with `text` and wait until it has nothing more to do: it waits for the
/// person (its last reply asked) or it is complete (the reply asked nothing: the tests' models
/// answer in plain text).
async fn run_to_a_stop(coder: &Coder, text: &str) -> RunId {
    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
    let worker = {
        let runtime = coder.runtime.clone();
        tokio::spawn(async move {
            runtime
                .run_worker(async {
                    let _ = rx.await;
                })
                .await
        })
    };
    let run = coder
        .runtime
        .start(AGENT_NAME, user_message(text), None)
        .await
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(20);
    loop {
        let view = coder.runtime.view(run).await.unwrap().expect("run exists");
        match view.status {
            RunStatus::Parked if view.waiting => break,
            RunStatus::Done => break,
            RunStatus::Failed => panic!("the run failed: {view:#?}"),
            _ => {}
        }
        assert!(Instant::now() < deadline, "timed out: {view:#?}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    let _ = stop.send(());
    worker.await.unwrap().unwrap();
    run
}

fn options() -> RuntimeOptions {
    RuntimeOptions {
        poll_interval: Duration::from_millis(20),
        ..RuntimeOptions::default()
    }
}

/// A folder that is a copy of the shipped one is the embedded agent: the same digest, the same
/// assembly (prompt, tools, limits) and the same card.
#[tokio::test]
async fn a_copy_of_the_shipped_folder_is_the_embedded_agent() {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    // The shipped files as they are, `mcp.json` included: the digest covers it.
    let tmp = common::folder();
    let files = files_of(&tmp);
    assert_eq!(files.describe().source, "folder");
    assert_eq!(files.describe().agent, AGENT_NAME);
    assert_eq!(
        files.describe().digest,
        AgentFiles::load(None).unwrap().describe().digest
    );
    assert!(files.warnings().is_empty(), "{:?}", files.warnings());

    let from_folder = coder_from(&files, &fx, &mock);
    let embedded = coder_from(&AgentFiles::Embedded, &fx, &mock);
    assert_eq!(from_folder.assembly().info(), embedded.assembly().info());
    assert_eq!(from_folder.subagents().len(), 2);

    let url: url::Url = "https://agents.example.com/coder/".parse().unwrap();
    assert_eq!(
        format!("{:?}", agent_card_from(&files, &url).unwrap()),
        format!("{:?}", agent_card(&url))
    );
}

/// The point of the feature: edit `instructions.md` in the folder and the model is sent the
/// edited prompt, with no rebuild. The limit is still the process's (`max_check_cycles`).
#[tokio::test]
async fn editing_the_folder_changes_what_the_model_is_sent() {
    let fx = Fixture::with(|s| {
        s.max_check_cycles = 5;
        s.create_repo_owners = vec!["acme".to_owned()];
    })
    .await;
    let tmp = folder();
    edit_instructions(&tmp, |text| format!("{text}\nAlways answer in French.\n"));
    let files = files_of(&tmp);

    let mock = Arc::new(MockModel::new());
    mock.push_text("Bonjour.");
    let agent = coder_from(&files, &fx, &mock);
    let coder = Coder::new(Arc::new(MemoryStore::new()), agent, &options());
    run_to_a_stop(&coder, "hi").await;

    let system = plain(&mock.requests()[0].system).unwrap();
    assert!(
        system.contains("\n\nAlways answer in French.\n\n"),
        "{system}"
    );
    assert!(system.contains("at most 5 times"), "{system}");
    assert_eq!(
        system,
        format!(
            "{}\n\nAlways answer in French.\n\n{}\n\n{}",
            expected_body(5),
            SKILLS.trim_end(),
            SESSIONS.trim_end()
        ),
        "the shipped prompt, and the edit"
    );
    // The embedded copy is what it was: the folder changed this process only.
    assert_eq!(
        coder_from(&AgentFiles::Embedded, &fx, &mock)
            .assembly()
            .info()[0]
            .prompt,
        expected_prompt(5)
    );
}

/// The card comes from the folder too, so a control plane that has no model serves it.
#[tokio::test]
async fn the_card_comes_from_the_folder() {
    let tmp = folder();
    edit_instructions(&tmp, |text| {
        text.replacen("  name: Adam", "  name: Cody", 1)
    });
    let url: url::Url = "https://agents.example.com/coder/".parse().unwrap();
    let card = agent_card_from(&files_of(&tmp), &url).unwrap();
    assert_eq!(card.name, "Cody");
    assert_eq!(card.url, url);
    assert_ne!(card.name, agent_card(&url).name);
}

/// A folder is the coder's: another name would strand the runs stored under `coder`.
#[tokio::test]
async fn a_folder_for_another_agent_is_refused_naming_the_field() {
    let tmp = folder();
    edit_instructions(&tmp, |text| text.replacen("name: coder", "name: other", 1));
    let error = AgentFiles::load(Some(tmp.path())).unwrap_err();
    assert!(matches!(error, AgentFilesError::Name { .. }), "{error}");
    let text = error.to_string();
    assert!(
        text.contains("name: coder") && text.contains("`other`"),
        "{text}"
    );
    assert_eq!(error.class(), ErrorClass::Invalid);
}

/// The process supplies `max_check_cycles`, so a folder must declare it; one that does not fails
/// at startup, naming the var, and so does a tool the coder does not have.
#[tokio::test]
async fn a_folder_that_disagrees_with_the_code_fails_at_assembly() {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    let model = || -> DynModel { mock.clone() };

    let tmp = folder();
    edit_instructions(&tmp, |text| {
        text.replacen("  max_check_cycles: 3\n", "", 1)
            .replace("{{max_check_cycles}}", "three")
    });
    let files = files_of(&tmp);
    let error = CoderAgent::try_from_files(
        &files,
        model(),
        "test-model",
        fx.env.clone(),
        coder_tools(&fx.env),
    )
    .err()
    .expect("a folder without the var is refused");
    assert!(error.to_string().contains("max_check_cycles"), "{error}");
    assert_eq!(error.class(), ErrorClass::Invalid);

    let tmp = folder();
    edit_instructions(&tmp, |text| {
        text.replacen("limits:", "tools: [run_comand]\nlimits:", 1)
    });
    let error = CoderAgent::try_from_files(
        &files_of(&tmp),
        model(),
        "test-model",
        fx.env.clone(),
        coder_tools(&fx.env),
    )
    .err()
    .expect("a tool the coder does not have is refused");
    let text = error.to_string();
    assert!(
        text.contains("run_comand") && text.contains("did you mean `run_command`"),
        "{text}"
    );
}

/// `tools:` in the folder narrows the coder's tools.
#[tokio::test]
async fn a_folder_may_narrow_the_tools() {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    let tmp = folder();
    edit_instructions(&tmp, |text| {
        text.replacen("limits:", "tools: [run_command, questions]\nlimits:", 1)
    });
    let agent = coder_from(&files_of(&tmp), &fx, &mock);
    assert_eq!(
        agent.assembly().info()[0].tools,
        [
            "run_command",
            "questions",
            "load_skill",
            "read_skill_file",
            "subagent_start",
            "subagent_send",
            "subagent_read",
            "subagent_edit",
            "subagent_close",
            "subagent_list"
        ],
        "the tools of the folder's `tools:`, the two skill tools (`tools:` does not filter them), \
         then the six that start and follow a subagent (`tools:` does not filter them either)"
    );
}

/// The shipped folder has two read-only helpers: each is a subagent whose tools are exactly the
/// two that look at a worktree, with nothing that writes, runs checks, delegates, publishes or asks.
#[tokio::test]
async fn the_shipped_folder_has_a_read_only_explorer_and_reviewer() {
    let (_fx, agent) = coder(3).await;
    let info = agent.assembly().info();
    for name in ["coder/explorer", "coder/reviewer"] {
        let sub = info
            .iter()
            .find(|i| i.name == name)
            .unwrap_or_else(|| panic!("{name} is missing: {info:#?}"));
        assert_eq!(sub.parent.as_deref(), Some(AGENT_NAME), "{name}");
        assert_eq!(
            sub.tools,
            [
                "read_file",
                "list_files",
                "find_files",
                "search_files",
                "read_output",
                "run_command"
            ],
            "{name}"
        );
        assert!(sub.skills.is_empty(), "{name}");
    }
    assert_eq!(agent.subagents().len(), 2);
}

/// A subagent's `read_file` reads a file of the worktree that the root run prepared: the coder's
/// tools work for the root of a child run.
#[tokio::test]
async fn a_subagent_reads_the_worktree_its_root_run_prepared() {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    let url = fx.remote_url();
    mock.push_tool_calls(vec![ToolCall {
        id: "c1".into(),
        name: "prepare_workspace".into(),
        arguments: json!({"repo_url": url, "base_branch": "main"}),
        ..Default::default()
    }])
    .push_tool_calls(vec![delegate("c2", "explorer", "what does README.md say?")])
    // The explorer's own turns.
    .push_tool_calls(vec![ToolCall {
        id: "e1".into(),
        name: "read_file".into(),
        arguments: json!({"path": "README.md"}),
        ..Default::default()
    }])
    .push_text("README.md:1 says widgets.")
    // The coder, back from the explorer.
    .push_text("The README says widgets.");
    let agent = coder_from(&AgentFiles::Embedded, &fx, &mock);
    let coder = Coder::new(Arc::new(MemoryStore::new()), agent, &options());
    run_to_a_stop(&coder, &format!("In {url}, what does the README say?")).await;

    let requests = mock.requests();
    assert_eq!(requests.len(), 5, "{requests:#?}");
    // The explorer saw its own prompt and the read of the file the coder's worktree has.
    assert!(
        requests[2]
            .system
            .as_deref()
            .is_some_and(|s| s.starts_with("You are the explorer")),
        "{:?}",
        requests[2].system
    );
    match requests[3].messages.last().unwrap() {
        Message::Tool {
            call_id,
            content,
            is_error,
            ..
        } => {
            assert_eq!(call_id, "e1");
            assert!(!is_error, "{content}");
            assert_eq!(content, "     1\twidgets\n[end: 1 lines]");
        }
        other => panic!("{other:?}"),
    }
    // And the coder got the explorer's answer, as the report of the session it started.
    match requests[4].messages.last().unwrap() {
        Message::Tool { content, .. } => {
            assert!(content.contains("report: done"), "{content}");
            assert!(content.contains("README.md:1 says widgets."), "{content}");
        }
        other => panic!("{other:?}"),
    }
}

/// Two scripts, told apart by who asks: a helper's system prompt opens with "You are the
/// reviewer" (or "explorer"). The coder's script is a function of its request, because the session id it writes
/// back is the child run's id, which only the first tool result carries. The two models run at
/// once, so one shared queue would be a race.
struct Routed {
    coder: Box<dyn Fn(&ModelRequest) -> ModelResponse + Send + Sync>,
    reviewer: Arc<MockModel>,
    /// The start of the helper's system prompt, which tells its requests from the coder's.
    helper: &'static str,
}

#[async_trait]
impl ModelClient for Routed {
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        if req
            .system
            .as_deref()
            .is_some_and(|s| s.starts_with(self.helper))
        {
            self.reviewer.complete(req).await
        } else {
            Ok((self.coder)(&req))
        }
    }

    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        let response = self.complete(req).await?;
        Ok(futures::StreamExt::boxed(futures::stream::iter([
            Ok(ModelDelta::Text(response.message.text())),
            Ok(ModelDelta::Finished(response)),
        ])))
    }
}

fn session_call(id: &str, name: &str, arguments: serde_json::Value) -> ModelResponse {
    ModelResponse::tool_calls(vec![ToolCall {
        id: id.into(),
        name: name.into(),
        arguments,
        ..Default::default()
    }])
}

/// The coder keeps a helper open across rounds (ADR 0045): the shipped `reviewer` is `sealed`, so a
/// start that names no mode leaves it open after its first report; the coder sends it a second
/// message, reads the second report and closes it. The reviewer's second round sees its first
/// prompt and report, and the coder's last answer comes after the close.
#[tokio::test]
async fn the_coder_keeps_its_reviewer_open_across_rounds_and_closes_it() {
    keeps_a_helper_open_across_rounds("reviewer", "review against main").await;
}

/// The same for the shipped `explorer` (ADR 0045 slice 8): it is `sealed` too, so a second
/// question reaches the explorer that read the repository for the first.
#[tokio::test]
async fn the_coder_keeps_its_explorer_open_across_rounds_and_closes_it() {
    keeps_a_helper_open_across_rounds("explorer", "where is the limit set?").await;
}

async fn keeps_a_helper_open_across_rounds(helper: &'static str, first_prompt: &'static str) {
    let fx = Fixture::new().await;
    let reviewer = Arc::new(MockModel::new());
    let seen: Arc<Cell<Vec<ModelRequest>>> = Arc::default();
    reviewer
        .push_text("major a.rs:1: a missed case")
        .push_text("no findings left");
    // The coder's turns, by the tool results its request holds: start, send, read, close, answer.
    let log = seen.clone();
    let coder = move |req: &ModelRequest| -> ModelResponse {
        log.with(|all| all.push(req.clone()));
        let results: Vec<(String, String)> = req
            .messages
            .iter()
            .filter_map(|m| match m {
                Message::Tool {
                    call_id, content, ..
                } => Some((call_id.clone(), content.clone())),
                _ => None,
            })
            .collect();
        let session = results
            .first()
            .and_then(|(_, text)| text.split_whitespace().nth(1))
            .unwrap_or_default()
            .to_owned();
        match results.len() {
            0 => session_call(
                "start",
                "subagent_start",
                json!({"agent": helper, "description": "look", "prompt": first_prompt,
                       "wait": true}),
            ),
            1 => session_call(
                "send",
                "subagent_send",
                json!({"session": session, "message": "and where is it read?"}),
            ),
            2 => session_call(
                "read",
                "subagent_read",
                json!({"session": session, "wait": true}),
            ),
            3 => session_call("close", "subagent_close", json!({"session": session})),
            _ => ModelResponse::text("asked twice, then closed"),
        }
    };
    let model: DynModel = Arc::new(Routed {
        coder: Box::new(coder),
        reviewer: reviewer.clone(),
        helper: if helper == "reviewer" {
            "You are the reviewer"
        } else {
            "You are the explorer"
        },
    });
    let def = AgentFiles::Embedded
        .def()
        .expect("the files make a definition")
        .mcp_tools(AGENT_NAME, adam_llm_agent::ToolSet::new());
    let agent = CoderAgent::try_from_def(
        def,
        model,
        "test-model",
        fx.env.clone(),
        coder_tools(&fx.env),
    )
    .expect("the files assemble");
    let coder = Coder::new(Arc::new(MemoryStore::new()), agent, &options());
    let run = run_to_a_stop(&coder, "review my change").await;

    let view = coder.runtime.view(run).await.unwrap().unwrap();
    assert_eq!(
        view.output.as_ref().unwrap()["text"],
        "asked twice, then closed",
        "{view:#?}"
    );

    // The reviewer had two rounds of one conversation: its second request holds the first prompt,
    // its first report and the message of the second round.
    let rounds = reviewer.requests();
    assert_eq!(rounds.len(), 2, "{rounds:#?}");
    let text_of = |req: &ModelRequest| format!("{:?}", req.messages);
    assert!(text_of(&rounds[0]).contains(first_prompt));
    let second = text_of(&rounds[1]);
    for kept in [first_prompt, "a missed case", "and where is it read?"] {
        assert!(second.contains(kept), "{kept} is not in {second}");
    }
    // The coder read the first report from the start, the second from the read, and the close
    // found an open session.
    let coder_requests = seen.get();
    let last = coder_requests.last().unwrap();
    let result = |call: &str| match last
        .messages
        .iter()
        .find(|m| matches!(m, Message::Tool { call_id, .. } if call_id == call))
    {
        Some(Message::Tool {
            content, is_error, ..
        }) => {
            assert!(!is_error, "{call}: {content}");
            content.clone()
        }
        _ => panic!("no result for {call}: {:#?}", last.messages),
    };
    assert!(result("start").contains("a missed case"));
    assert!(result("send").contains("\"round\":2"), "{}", result("send"));
    // The wait of the read parks the run and the loop writes the result under a call id of its own.
    let second_report = last.messages.iter().any(|m| {
        matches!(m, Message::Tool { content, .. }
            if content.contains("round 2, idle") && content.contains("no findings left"))
    });
    assert!(second_report, "{:#?}", last.messages);
    assert!(result("close").contains("closed"), "{}", result("close"));
}

/// A helper outlives the person's message (ADR 0045 slice 8): the sessions belong to the
/// conversation, not to the run. The first run starts a `sealed` explorer, gets its report and
/// ends; the person's next message in the same conversation continues it as a new run, whose
/// history holds the session id, and that run sends the explorer a second question and closes it.
/// The explorer's second round sees its first prompt and report.
#[tokio::test]
async fn a_helper_kept_open_is_still_there_at_the_persons_next_message() {
    let fx = Fixture::new().await;
    let explorer = Arc::new(MockModel::new());
    explorer
        .push_text("config.rs:7 sets it")
        .push_text("main.rs:3 reads it");
    let coder = |req: &ModelRequest| -> ModelResponse {
        let results: Vec<String> = req
            .messages
            .iter()
            .filter_map(|m| match m {
                Message::Tool { content, .. } => Some(content.clone()),
                _ => None,
            })
            .collect();
        let session = results
            .first()
            .and_then(|text| text.split_whitespace().nth(1))
            .unwrap_or_default()
            .to_owned();
        let second_message = format!("{:?}", req.messages).contains("and who reads it?");
        match (second_message, results.len()) {
            (_, 0) => session_call(
                "start",
                "subagent_start",
                json!({"agent": "explorer", "description": "look", "prompt": "where is the limit set?",
                       "wait": true}),
            ),
            (false, _) => ModelResponse::text("it is set in config.rs"),
            (true, 1) => session_call(
                "send",
                "subagent_send",
                json!({"session": session, "message": "and who reads it?"}),
            ),
            (true, 2) => session_call(
                "read",
                "subagent_read",
                json!({"session": session, "wait": true}),
            ),
            (true, 3) => session_call("close", "subagent_close", json!({"session": session})),
            (true, _) => ModelResponse::text("read in main.rs, explorer closed"),
        }
    };
    let model: DynModel = Arc::new(Routed {
        coder: Box::new(coder),
        reviewer: explorer.clone(),
        helper: "You are the explorer",
    });
    let def = AgentFiles::Embedded
        .def()
        .expect("the files make a definition")
        .mcp_tools(AGENT_NAME, adam_llm_agent::ToolSet::new());
    let agent = CoderAgent::try_from_def(
        def,
        model,
        "test-model",
        fx.env.clone(),
        coder_tools(&fx.env),
    )
    .expect("the files assemble");
    let coder = Coder::new(Arc::new(MemoryStore::new()), agent, &options());

    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
    let worker = {
        let runtime = coder.runtime.clone();
        tokio::spawn(async move {
            runtime
                .run_worker(async {
                    let _ = rx.await;
                })
                .await
        })
    };
    let finished = |run: RunId| {
        let runtime = coder.runtime.clone();
        async move {
            let deadline = Instant::now() + Duration::from_secs(20);
            loop {
                let view = runtime.view(run).await.unwrap().expect("run exists");
                match view.status {
                    RunStatus::Parked if view.waiting => return view,
                    RunStatus::Done => return view,
                    RunStatus::Failed => panic!("the run failed: {view:#?}"),
                    _ => {}
                }
                assert!(Instant::now() < deadline, "timed out: {view:#?}");
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
    };
    let conversation = Some("person:thread-1");
    let first = coder
        .runtime
        .start(
            AGENT_NAME,
            user_message("where is the limit set?"),
            conversation,
        )
        .await
        .unwrap();
    let view = finished(first).await;
    assert_eq!(
        view.output.as_ref().unwrap()["text"],
        "it is set in config.rs"
    );
    let second = coder
        .runtime
        .start_continuing(
            AGENT_NAME,
            user_message("and who reads it?"),
            conversation,
            first,
        )
        .await
        .unwrap();
    assert_ne!(first, second, "the first run had ended");
    let view = finished(second).await;
    let _ = stop.send(());
    worker.await.unwrap().unwrap();
    assert_eq!(
        view.output.as_ref().unwrap()["text"],
        "read in main.rs, explorer closed",
        "{view:#?}"
    );

    // One explorer, two rounds of one conversation across the two runs.
    let rounds = explorer.requests();
    assert_eq!(rounds.len(), 2, "{rounds:#?}");
    let second_round = format!("{:?}", rounds[1].messages);
    for kept in [
        "where is the limit set?",
        "config.rs:7 sets it",
        "and who reads it?",
    ] {
        assert!(
            second_round.contains(kept),
            "{kept} is not in {second_round}"
        );
    }
}

/// The one-shot call of before ADR 0089 slice C4, as the coder's model writes it now:
/// `subagent_start` on `agent` with `mode: one_shot` and `wait: true`.
fn delegate(id: &str, agent: &str, prompt: &str) -> ToolCall {
    ToolCall {
        id: id.into(),
        name: "subagent_start".into(),
        arguments: json!({"agent": agent, "description": "the task", "prompt": prompt,
                          "mode": "one_shot", "wait": true}),
        ..Default::default()
    }
}

/// The subagents of a folder are registered beside the coder and the shipped ones: the model starts
/// one with `subagent_start`, a child run answers, and the coder goes on with the child's text.
#[tokio::test]
async fn a_subagent_of_the_folder_is_registered_and_runs_as_a_child() {
    let fx = Fixture::new().await;
    let tmp = folder();
    std::fs::create_dir_all(tmp.path().join("agent/subagents")).unwrap();
    std::fs::write(
        tmp.path().join("agent/subagents/summariser.md"),
        "---\ndescription: Summarises a diff.\ntools: [run_command]\n---\nYou summarise diffs.\n",
    )
    .unwrap();
    let files = files_of(&tmp);

    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![delegate("c1", "summariser", "summarise the diff")])
        .push_text("LGTM, nothing to fix.")
        .push_text("The summariser is happy.");
    let agent = coder_from(&files, &fx, &mock);
    let info = agent.assembly().info();
    assert_eq!(
        info.iter().map(|i| i.name.as_str()).collect::<Vec<_>>(),
        [
            "coder",
            "coder/explorer",
            "coder/reviewer",
            "coder/summariser"
        ]
    );
    assert_eq!(agent.subagents().len(), 3);
    // The tools are the shipped folder's: the six session tools last, none named after a
    // subagent; the new one is in the roster of `subagent_start`.
    let tools = &info[0].tools;
    assert!(!tools.iter().any(|t| t == "summariser"), "{tools:?}");
    assert_eq!(tools.last().map(String::as_str), Some("subagent_list"));

    let coder = Coder::new(Arc::new(MemoryStore::new()), agent, &options());
    run_to_a_stop(&coder, "have it summarised").await;

    let requests = mock.requests();
    assert_eq!(requests.len(), 3);
    let offered =
        |r: &ModelRequest| -> Vec<String> { r.tools.iter().map(|t| t.name.clone()).collect() };
    let start = requests[0]
        .tools
        .iter()
        .find(|t| t.name == "subagent_start")
        .expect("subagent_start");
    assert_eq!(
        start.parameters["properties"]["agent"]["enum"],
        json!(["explorer", "reviewer", "summariser"])
    );
    // The child: its own prompt and the one tool it picked from the coder's.
    assert_eq!(
        plain(&requests[1].system).as_deref(),
        Some("You summarise diffs.")
    );
    assert_eq!(offered(&requests[1]), ["run_command", "current_time"]);
    // The coder goes on with what the child said.
    match requests[2].messages.last().unwrap() {
        Message::Tool {
            call_id, content, ..
        } => {
            assert_eq!(call_id, "c1");
            assert!(content.contains("LGTM, nothing to fix."), "{content}");
        }
        other => panic!("{other:?}"),
    }
}

/// A model that answers the way the `mock-coder` greeting mapping of `dev/wiremock/mock-openai`
/// does: it reads the two persona lines at the top of its system prompt (`Your name is X.`, `In one
/// sentence: Y.`) and greets back with them. It is a scripted model whose script is the prompt, so
/// what a test edits in the folder is what the answer says.
struct PersonaModel {
    answers: Cell<Vec<String>>,
}

impl PersonaModel {
    fn new() -> Arc<Self> {
        Arc::new(Self {
            answers: Cell::new(Vec::new()),
        })
    }

    fn answers(&self) -> Vec<String> {
        self.answers.get()
    }
}

#[async_trait]
impl ModelClient for PersonaModel {
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        let system = req.system.unwrap_or_default();
        let line = |prefix: &str| {
            system
                .lines()
                .find_map(|l| l.strip_prefix(prefix))
                .map(|rest| rest.trim_end_matches('.').to_owned())
                .ok_or_else(|| ModelError::invalid_request(format!("no `{prefix}` line")))
        };
        let answer = format!(
            "Hi! I'm {}. {}. What can I help with?",
            line("Your name is ")?,
            line("In one sentence: ")?
        );
        self.answers.with(|state| state.push(answer.clone()));
        Ok(ModelResponse::text(answer))
    }

    /// The coder streams its model calls: the greeting is written in two pieces and then whole.
    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        let response = self.complete(req).await?;
        let text = response.message.text();
        let middle = text
            .char_indices()
            .nth(text.chars().count() / 2)
            .map_or(text.len(), |(at, _)| at);
        let (head, tail) = (text[..middle].to_owned(), text[middle..].to_owned());
        Ok(futures::StreamExt::boxed(futures::stream::iter([
            Ok(ModelDelta::Text(head)),
            Ok(ModelDelta::Text(tail)),
            Ok(ModelDelta::Finished(response)),
        ])))
    }
}

/// "hi" gets a greeting that carries the name and the one-sentence summary, not a request for a
/// task and not a tool call, and the run waits for the answer; editing the persona lines in the
/// mounted folder changes what is said, with no rebuild. (The model here is scripted by the
/// prompt; what a live model does with it is unverified.)
#[tokio::test]
async fn a_greeting_gets_a_greeting_and_the_folder_changes_what_it_says() {
    let fx = Fixture::new().await;

    let greet = |files: AgentFiles| {
        let fx = &fx;
        async move {
            let model = PersonaModel::new();
            let dynamic: DynModel = model.clone();
            let def = files
                .def()
                .unwrap()
                .mcp_tools(AGENT_NAME, adam_llm_agent::ToolSet::new());
            let agent = CoderAgent::try_from_def(
                def,
                dynamic,
                "test-model",
                fx.env.clone(),
                coder_tools(&fx.env),
            )
            .unwrap();
            let coder = Coder::new(Arc::new(MemoryStore::new()), agent, &options());
            let run = run_to_a_stop(&coder, "hi").await;
            let view = coder.runtime.view(run).await.unwrap().unwrap();
            assert!(view.artifacts.is_empty(), "no tool ran: {view:#?}");
            let answers = model.answers();
            assert_eq!(answers.len(), 1, "one turn, no tool calls: {answers:?}");
            // The greeting is the question the run waits on, and the question says which stream the
            // words were (the model streams its calls), so that a client that read the pieces knows
            // this text for what they were.
            assert!(view.state.to_string().contains(&answers[0]), "{view:#?}");
            assert_eq!(view.state["pending_wait"]["question"], answers[0]);
            let stream = view.state["pending_wait"]["stream"]
                .as_str()
                .expect("the question names the stream of its words");
            assert!(stream.starts_with(&format!("{run}-m0-")), "{stream}");
            answers[0].clone()
        }
    };

    let shipped = greet(AgentFiles::Embedded).await;
    assert!(
        shipped.starts_with("Hi! I'm Adam. I answer questions"),
        "{shipped}"
    );
    assert!(shipped.ends_with("What can I help with?"));

    let tmp = folder();
    edit_instructions(&tmp, |text| {
        text.replacen("display_name: Adam", "display_name: Cody", 1)
            .replacen(
                "In one sentence: I answer questions, research, write documents and turn coding tasks into verified pull requests.",
                "In one sentence: I only fix typos.",
                1,
            )
    });
    let edited = greet(files_of(&tmp)).await;
    assert_eq!(
        edited,
        "Hi! I'm Cody. I only fix typos. What can I help with?"
    );
    assert!(
        fx.agent_branches().is_empty(),
        "nothing was prepared or pushed"
    );
}

/// `display_name` is the one var of the persona: a folder that renames it renames the prompt.
#[tokio::test]
async fn the_display_name_var_is_the_name_in_the_prompt() {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    let tmp = folder();
    edit_instructions(&tmp, |text| {
        text.replacen("display_name: Adam", "display_name: Cody", 1)
    });
    let agent = coder_from(&files_of(&tmp), &fx, &mock);
    let prompt = &agent.assembly().info()[0].prompt;
    assert!(
        prompt.starts_with("Your name is Cody.\nIn one sentence: "),
        "{prompt}"
    );
    assert!(prompt.contains("You are Cody."), "{prompt}");
    assert!(!prompt.contains("Adam"), "{prompt}");
}

// ------------------------------------------------------------------ mcp.json tools

/// The token the test MCP server wants, and the variable a folder's `mcp.json` reads it from.
const MCP_TOKEN: &str = "mcp-tok-7d1c4e90-secret";
const MCP_TOKEN_VAR: &str = "TEST_MCP_TOKEN";

/// `agent/mcp.json` of `folder`: one server `test` at `url` that takes the token from
/// `${TEST_MCP_TOKEN}` and offers only `echo`.
fn write_mcp_json(folder: &tempfile::TempDir, url: &str) {
    std::fs::write(
        folder.path().join("agent/mcp.json"),
        format!(
            r#"{{"mcpServers": {{"test": {{"type": "http", "url": "{url}",
                "headers": {{"Authorization": "Bearer ${{{MCP_TOKEN_VAR}}}"}},
                "tools": ["echo"]}}}}}}"#
        ),
    )
    .unwrap();
}

/// The folder's definition with the servers of its `mcp.json` connected, as `serve` does it. The
/// token is given in code (`AgentDef::env`), so no test touches the process environment.
async fn connected_def(
    files: &AgentFiles,
    policy: &McpPolicy,
) -> Result<adam::AgentDef, Box<adam::AssemblyError>> {
    files
        .def()?
        .env(MCP_TOKEN_VAR, MCP_TOKEN)
        .connect_mcp(policy)
        .await
        .map_err(Box::new)
}

/// A folder with an `mcp.json` gives the coder the tools of its servers, named `<server>__<tool>`
/// after its seven, and a call by the model reaches the server and comes back as the tool's
/// result. The token reaches the server from `${TEST_MCP_TOKEN}`.
#[tokio::test]
async fn a_folder_with_an_mcp_json_gives_the_coder_the_tools_of_its_servers() {
    let fx = Fixture::new().await.offering_creation();
    let server = TestHttpServer::start(Some(MCP_TOKEN)).await;
    let tmp = folder();
    write_mcp_json(&tmp, &server.url());
    let files = files_of(&tmp);

    let def = connected_def(&files, &McpPolicy::default()).await.unwrap();
    let mock = Arc::new(MockModel::new());
    mock.push_tool_calls(vec![ToolCall {
        id: "m1".into(),
        name: "test__echo".into(),
        arguments: json!({"text": "ping"}),
        ..Default::default()
    }])
    .push_text("The server said ping.");
    let model: DynModel = mock.clone();
    let agent = CoderAgent::try_from_def(
        def,
        model,
        "test-model",
        fx.env.clone(),
        coder_tools(&fx.env),
    )
    .expect("the folder assembles with its MCP tools");
    let tools = &agent.assembly().info()[0].tools;
    // The coder's own tools, the server's, then the skill tools and the six session tools.
    let own = TOOLS.len() - 8;
    assert_eq!(tools.len(), TOOLS.len() + 1, "{tools:?}");
    assert_eq!(&tools[..own], &TOOLS[..own]);
    assert_eq!(tools[own], "test__echo");
    assert_eq!(&tools[own + 1..], &TOOLS[own..]);

    let coder = Coder::new(Arc::new(MemoryStore::new()), agent, &options());
    run_to_a_stop(&coder, "echo ping").await;

    assert_eq!(server.calls(), 1, "the call reached the server");
    assert!(
        server
            .authorizations()
            .iter()
            .all(|a| a == &format!("Bearer {MCP_TOKEN}")),
        "{:?}",
        server.authorizations()
    );
    let requests = mock.requests();
    assert_eq!(requests.len(), 2);
    assert!(
        requests[0].tools.iter().any(|t| t.name == "test__echo"),
        "the model is offered the tool"
    );
    match requests[1].messages.last().unwrap() {
        Message::Tool {
            call_id,
            content,
            is_error,
            ..
        } => {
            assert_eq!(call_id, "m1");
            assert_eq!(content, "ping");
            assert!(!is_error);
        }
        other => panic!("{other:?}"),
    }
}

/// The eleven read tools of the shipped `mcp.json`, in its order: what the model may call of the
/// GitHub MCP server, and all of it (`tools:` is an allow-list, and the server is also started
/// with `--read-only`). `get_me` is not among them: it asks GitHub who the authenticated *user* is,
/// which a GitHub App is not, so the call could only fail.
const GITHUB_TOOLS: [&str; 11] = [
    "search_repositories",
    "get_file_contents",
    "list_branches",
    "list_commits",
    "get_commit",
    "search_code",
    "list_issues",
    "issue_read",
    "search_issues",
    "list_pull_requests",
    "pull_request_read",
];

/// The shipped `mcp.json` is the official GitHub MCP server over **http**, at the sidecar of the
/// pod (127.0.0.1:8082), and says nothing about credentials: no `env`, no `headers`, no key or
/// token (the deployment gives each call its bearer, `GitHubReadBearer`, ADR 0017). It lists the
/// eleven read tools above and no others; the server itself is started read-only with four
/// toolsets, by the deployment.
#[test]
fn the_shipped_mcp_json_names_the_github_server_read_only() {
    use adam::agent_fs::{McpServer, RemoteKind};

    let def = AgentFiles::Embedded.def().unwrap();
    let config = def
        .manifest()
        .mcp
        .as_ref()
        .expect("the shipped agent has an mcp.json");
    assert_eq!(config.servers.keys().collect::<Vec<_>>(), ["github"]);
    let McpServer::Remote {
        kind,
        url,
        headers,
        tools,
        optional,
        files,
        settings,
        ..
    } = &config.servers["github"]
    else {
        panic!(
            "the GitHub server is a sidecar reached over http: {:?}",
            config.servers["github"]
        );
    };
    assert_eq!(*kind, RemoteKind::Http);
    assert!(
        !*optional,
        "GitHub is the coder's one required server: without it a worker must not start"
    );
    assert!(!*files, "GitHub answers in text: nothing of it is shared");
    assert!(
        !settings.instructions,
        "the coder's prompt already covers GitHub, and its bearer per call has no session to ask"
    );
    assert!(
        !settings.prompts,
        "its bearer per call has no session to ask for prompts, and a control plane would refuse /github__..."
    );
    assert_eq!(url, "http://127.0.0.1:8082/");
    assert!(
        headers.is_empty(),
        "no credential in the file, the deployment's bearer is the only one: {headers:?}"
    );
    assert_eq!(tools.as_deref(), Some(&GITHUB_TOOLS.map(String::from)[..]));
    // Nothing that writes: every name is a read, and none of the verbs of the server's write tools.
    for tool in GITHUB_TOOLS {
        for verb in [
            "create_", "update_", "delete_", "push_", "merge_", "add_", "fork_", "request_",
            "assign_", "dismiss_", "enable_", "disable_", "set_", "remove_", "resolve_", "submit_",
        ] {
            assert!(!tool.starts_with(verb), "{tool} writes");
        }
    }
    // Nothing in the file refers to a variable: no token, no key, no host.
    assert!(
        config.env_references().is_empty(),
        "the file reads no variable: {:?}",
        config.env_references()
    );
    let text = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("agent/mcp.json"),
    )
    .unwrap();
    for word in ["Authorization", "TOKEN", "KEY", "env\""] {
        assert!(!text.contains(word), "{word} is in mcp.json:\n{text}");
    }
}

/// The shipped file is only half of the server's configuration: the deployment binds the server's
/// name to an origin and the coder's credentials. Without that binding nothing sends the sidecar a
/// credential, and **a binding to another origin refuses the file** (fail closed, 78 at startup):
/// what the agent's files name is never sent a bearer the deployment gave for somewhere else. A
/// server that is not there is a transient failure (69: the sidecar may be starting).
#[tokio::test]
async fn the_shipped_mcp_json_reaches_its_server_only_at_the_origin_the_deployment_bound() {
    use std::sync::Arc;

    use adam_coder::GitHubReadBearer;
    use adam_workspace::{DynGitCredentials, StaticToken};

    let creds: DynGitCredentials = Arc::new(StaticToken::new("ghp_binding_test_token"));
    let bearer = Arc::new(GitHubReadBearer::new(creds, "github.com", false));
    let elsewhere =
        McpPolicy::default().bearer_per_call("github", "http://127.0.0.1:9", bearer.clone());
    let error = AgentFiles::Embedded
        .def()
        .unwrap()
        .connect_mcp(&elsewhere)
        .await
        .expect_err("the file names another origin than the one the deployment bound");
    assert!(error.to_string().contains("github"), "{error}");
    assert!(
        !error.to_string().contains("ghp_binding_test_token"),
        "{error}"
    );
    assert_eq!(error.class(), ErrorClass::Invalid, "{error}");

    // At the bound origin, with nothing listening: the server may be up later.
    let here = McpPolicy::default().bearer_per_call("github", "http://127.0.0.1:8082", bearer);
    if std::net::TcpStream::connect("127.0.0.1:8082").is_ok() {
        return; // something else of this machine is on the sidecar's port: nothing to assert
    }
    let error = AgentFiles::Embedded
        .def()
        .unwrap()
        .connect_mcp(&here)
        .await
        .expect_err("nothing listens at the sidecar's address");
    assert_eq!(error.class(), ErrorClass::Transient, "{error}");
}

/// A folder whose `mcp.json` lists servers that were never connected is refused at assembly, not
/// bound without them (fail closed): `try_from_files` is the sync path and cannot connect.
#[tokio::test]
async fn an_mcp_json_that_was_not_connected_is_refused_at_assembly() {
    let fx = Fixture::new().await;
    let tmp = folder();
    write_mcp_json(&tmp, "http://127.0.0.1:9/mcp");
    let mock = Arc::new(MockModel::new());
    let model: DynModel = mock.clone();
    let error = CoderAgent::try_from_files(
        &files_of(&tmp),
        model,
        "test-model",
        fx.env.clone(),
        coder_tools(&fx.env),
    )
    .err()
    .expect("servers that were not connected are refused");
    let text = error.to_string();
    assert!(text.contains("mcp.json"), "{text}");
    assert_eq!(error.class(), ErrorClass::Invalid);
}

/// What the deployment's policy refuses is refused before anything starts, with the class that
/// decides the exit code: a local process, a `${VAR}` in a URL and an unset variable are the
/// deployment's mistakes (78); a server that is down may be up later (69).
#[tokio::test]
async fn the_policy_and_the_servers_decide_what_a_folder_may_connect() {
    let tmp = folder();
    std::fs::write(
        tmp.path().join("agent/mcp.json"),
        r#"{"mcpServers": {"local": {"command": "adam-mcp-test-server"}}}"#,
    )
    .unwrap();
    let files = files_of(&tmp);
    let error = connected_def(&files, &McpPolicy::default())
        .await
        .expect_err("a local process is not allowed by default");
    assert!(error.to_string().contains("local process"), "{error}");
    assert_eq!(error.class(), ErrorClass::Invalid);

    // A `${VAR}` in a URL: refused unless the deployment opts in (MCP_ALLOW_URL_VARS), and then
    // read from the variables like a header is.
    let server = TestHttpServer::start(Some(MCP_TOKEN)).await;
    let tmp = folder();
    write_mcp_json(&tmp, "${TEST_MCP_URL}");
    let files = files_of(&tmp);
    let with_url = |files: &AgentFiles| {
        files
            .def()
            .unwrap()
            .env(MCP_TOKEN_VAR, MCP_TOKEN)
            .env("TEST_MCP_URL", server.url())
    };
    let error = with_url(&files)
        .connect_mcp(&McpPolicy::default())
        .await
        .expect_err("a variable in a URL is refused by default");
    assert!(error.to_string().contains("TEST_MCP_URL"), "{error}");
    assert!(!error.to_string().contains(&server.url()), "{error}");
    assert_eq!(error.class(), ErrorClass::Invalid);
    with_url(&files)
        .connect_mcp(&McpPolicy::default().allow_url_secrets(true))
        .await
        .expect("and read from the variables once the deployment opts in");

    // A variable nobody set.
    let error = files
        .def()
        .unwrap()
        .env("TEST_MCP_URL", server.url())
        .connect_mcp(&McpPolicy::default().allow_url_secrets(true))
        .await
        .expect_err("the token variable is unset");
    assert!(error.to_string().contains(MCP_TOKEN_VAR), "{error}");
    assert_eq!(error.class(), ErrorClass::Invalid);

    // A server that is down: transient, so exit 69 and a supervisor retries.
    let tmp = folder();
    write_mcp_json(&tmp, "http://127.0.0.1:1/mcp");
    let error = connected_def(&files_of(&tmp), &McpPolicy::default())
        .await
        .expect_err("nothing listens on port 1");
    assert_eq!(error.class(), ErrorClass::Transient, "{error}");
}

/// `read_output` through the real `CoderAgent` (not a context with a store put in by hand): the model
/// runs a long command, then reads the id from its result. The agent puts the keeper in the state of
/// the tools: without it the second call fails.
#[tokio::test]
async fn the_model_reads_a_long_command_back_through_the_real_coder_agent() {
    let fx = Fixture::new().await;
    let mock = Arc::new(MockModel::new());
    let model: DynModel = mock.clone();
    let agent = CoderAgent::new(model, "test-model", fx.env.clone());
    let store: DynStore = Arc::new(MemoryStore::new());
    let rt = Runtime::builder(store)
        .agent(agent)
        .poll_interval(Duration::from_millis(20))
        .build();
    let run = rt
        .start(
            AGENT_NAME,
            user_message(format!("look around {}", fx.remote_url())),
            None,
        )
        .await
        .unwrap();
    let id = adam_llm_agent::output_id(&run.to_string(), "c2");
    mock.push_tool_calls(vec![common::call(
        "c1",
        "prepare_workspace",
        json!({"repo_url": fx.remote_url(), "base_branch": "main"}),
    )])
    .push_tool_calls(vec![common::call(
        "c2",
        "run_command",
        json!({"command": "seq 1 30000"}),
    )])
    .push_tool_calls(vec![common::call(
        "c3",
        "read_output",
        json!({"id": id, "offset": 2001, "limit": 3}),
    )])
    .push_text("done");
    let (stop, rx) = tokio::sync::oneshot::channel::<()>();
    let worker = {
        let rt = rt.clone();
        tokio::spawn(async move {
            rt.run_worker(async {
                let _ = rx.await;
            })
            .await
        })
    };
    let deadline = Instant::now() + Duration::from_secs(60);
    let _view = loop {
        let view = rt.view(run).await.unwrap().expect("run exists");
        match view.status {
            RunStatus::Done => break view,
            RunStatus::Failed => panic!("the run failed: {view:#?}"),
            _ => {}
        }
        assert!(Instant::now() < deadline, "timed out: {view:#?}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    let _ = stop.send(());
    worker.await.unwrap().unwrap();

    let state = rt.state(run).await.unwrap().expect("the run");
    let state: adam_llm_agent::Conversation = serde_json::from_value(state).unwrap();
    let said: Vec<(String, bool)> = state
        .messages
        .iter()
        .filter_map(|m| match m {
            adam_model::Message::Tool {
                content, is_error, ..
            } => Some((content.clone(), *is_error)),
            _ => None,
        })
        .collect();
    assert_eq!(said.len(), 3, "{said:?}");
    assert!(
        said[1].0.contains(&format!("kept as {id}")),
        "{}",
        said[1].0
    );
    assert_eq!(
        said[2],
        (
            "2001\n2002\n2003\n[more: 27997 lines left; next page: offset=2004]".to_owned(),
            false
        )
    );
}

/// The coder ships two skills of its own (ADR 0044, decision 8), written for it: each parses as the
/// loader reads a skill with no finding, is short, says only what it can do (every tool it names is
/// one the coder has) and is in the catalog of the prompt, which the pinned `skills.txt` holds.
#[tokio::test]
async fn the_coders_skills_parse_and_are_in_the_catalog() {
    use adam::agent_fs::{SkillLayout, parse_skill};

    let shipped = [
        (
            "discover-checks",
            include_str!("../agent/skills/discover-checks/SKILL.md"),
        ),
        (
            "pull-request-text",
            include_str!("../agent/skills/pull-request-text/SKILL.md"),
        ),
    ];
    let (_fx, agent) = coder(3).await;
    let info = &agent.assembly().info()[0];
    assert_eq!(
        info.skills,
        shipped.map(|(name, _)| name),
        "the folder's skills, by name"
    );
    let tool_names: Vec<String> = info.tools.clone();
    for (name, text) in shipped {
        let mut findings = Vec::new();
        let skill = parse_skill(
            std::path::Path::new(&format!("agent/skills/{name}/SKILL.md")),
            text,
            name,
            SkillLayout::Directory,
            &mut findings,
        )
        .unwrap_or_else(|| panic!("{name} does not parse: {findings:?}"));
        assert!(findings.is_empty(), "{name}: {findings:?}");
        assert_eq!(skill.name, name);
        assert!(
            (40..=300).contains(&skill.description.chars().count()),
            "{name}: a description the catalog can carry on every request: {}",
            skill.description
        );
        assert!(
            text.lines().count() <= 150,
            "{name}: about 150 lines at most"
        );
        assert!(
            !skill.body.to_lowercase().contains("opencode") && skill.body.contains("\n## "),
            "{name}"
        );
        assert!(
            info.prompt.contains(&format!(
                "<name>{name}</name>\n    <description>{}</description>",
                skill.description
            )),
            "{name} is in the catalog"
        );
        // The tools a skill names are the coder's: `snake_case` words in backticks.
        for word in skill.body.split('`').skip(1).step_by(2) {
            let is_name =
                word.contains('_') && word.chars().all(|c| c.is_ascii_lowercase() || c == '_');
            // `pull_request` is the name of a CI event, not a tool.
            if is_name && word != "pull_request" {
                assert!(
                    tool_names.iter().any(|t| t == word),
                    "{name} names `{word}`, which is not a tool of the coder"
                );
            }
        }
    }
    // Neither skill bundles a file: the catalog is the whole section but for the fixed sentence.
    assert!(!info.prompt.contains("<skill_resources>"));
    assert!(info.prompt.ends_with(SESSIONS.trim_end()));
    // And no line was added to the instructions: the body is the snapshot, then the catalog, then
    // the session tools' section.
    assert_eq!(info.prompt, expected_prompt(3));
}

/// The deployment's model profile gives the coder's model reasoning levels (`MODEL_ALIASES_FILE`,
/// `reasoning/v1`): the card the router serves lists them and the level the folder or the profile
/// resolved, and the backend refuses an effort the model does not take before anything is written
/// (ADR 0063, decision 5).
#[tokio::test]
async fn the_coder_takes_the_reasoning_levels_of_its_models_profile() {
    use a2a::{Message as A2aMessage, Part, Role};
    use adam_a2a::{Caller, REASONING_EXTENSION, TaskBackend as _};
    use adam_llm_agent::ToolSet;
    use adam_model::ModelProfiles;

    let fx = Fixture::new().await;
    let profiles = ModelProfiles::parse_json(
        r#"{"profiles": {"test-model": {"reasoningEfforts": ["low", "high"], "reasoningWire": "reasoning_effort"}}}"#,
    )
    .expect("valid profiles");
    let model: DynModel = Arc::new(MockModel::new());
    let def = AgentFiles::Embedded
        .def()
        .unwrap()
        .mcp_tools(AGENT_NAME, ToolSet::new());
    let agent = CoderAgent::try_from_def_with_profiles(
        def,
        model,
        "test-model",
        profiles,
        fx.env.clone(),
        coder_tools(&fx.env),
    )
    .expect("the coder assembles against the model's profile");
    let coder = Coder::new(
        Arc::new(MemoryStore::new()),
        agent,
        &RuntimeOptions::default(),
    );

    // The card of the process: the root model's levels, each once, lowest first. The embedded folder
    // sets no `reasoning_effort`, so there is no `default` member.
    let url: url::Url = "https://agents.example.com/coder/".parse().unwrap();
    let efforts = coder
        .backend
        .reasoning_efforts()
        .expect("the model takes a level");
    assert_eq!(
        efforts.levels(AGENT_NAME),
        [
            adam_model::ReasoningEffort::Low,
            adam_model::ReasoningEffort::High
        ]
    );
    let card = adam_service::card_with_reasoning(agent_card(&url), efforts, coder.backend.agent());
    let entry = card
        .extensions
        .iter()
        .find(|e| e.uri == REASONING_EXTENSION)
        .expect("the card lists reasoning/v1");
    assert!(!entry.required);
    assert_eq!(
        serde_json::Value::Object(entry.params.clone()),
        json!({"efforts": ["low", "high"]})
    );

    // A level the model does not take is refused, naming the levels, before anything is written.
    let mut message = A2aMessage::new(Role::User, vec![Part::text("hi")]);
    message.message_id = "m-effort".into();
    message.metadata = Some(std::collections::HashMap::from([(
        REASONING_EXTENSION.to_owned(),
        json!({"effort": "medium"}),
    )]));
    let error = coder
        .backend
        .submit(
            Caller::new("token-0").with_extensions([REASONING_EXTENSION]),
            message,
            None,
            None,
        )
        .await
        .expect_err("medium is not one of the model's levels");
    assert!(
        matches!(&error, adam_a2a::BackendError::InvalidParams(m)
            if m.contains("does not take") && m.contains("low, high")),
        "{error:?}"
    );
}

/// `resources/v1` (ADR 0117) reports the very pools the agent asks: the admission the worker built
/// is the one the agent gives, and the source over it says its ceilings and what is held.
#[tokio::test]
async fn the_agent_gives_the_pools_it_asks_for_resources() {
    let budget = adam_budget::Budget::builder().model_calls(3).build();
    let admission: adam_budget::DynAdmission =
        Arc::new(adam_admission_local::LocalAdmission::new(budget));
    let fx = Fixture::with({
        let admission = Arc::clone(&admission);
        move |s| s.admission = Some(admission)
    })
    .await;
    let model: DynModel = Arc::new(MockModel::new());
    let agent = CoderAgent::new(model, "test-model", fx.env.clone());
    let source = adam_a2a_runtime::admission_usage(agent.admission().expect("the pools"));
    let usage = source().expect("the pools can be read");
    let report = adam_a2a_runtime::resources_report(&usage);
    assert_eq!(
        report["pools"]["modelCalls"],
        serde_json::json!({"limit": 3, "inUse": 0, "waiting": 0})
    );
    let _seat = admission
        .admit(adam_budget::Ask::new(adam_budget::Pool::ModelCalls, "c1"))
        .await
        .expect("a seat");
    let held = adam_a2a_runtime::resources_report(&source().unwrap());
    assert_eq!(held["pools"]["modelCalls"]["inUse"], 1);
}

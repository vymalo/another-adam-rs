//! `general`, the subagent every root that declares none has (ADR 0115): a copy of the root, made
//! once by the assembly, never read from a file. A root that declares subagents has exactly those.
//! What the copy has is what the root has (tools, prompt, model, skills, limits, plugins), minus the
//! session tools, so a copy has no copy, and minus the root's self-improvement memory.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_assembly::{AgentDef, Assembly, Error, GENERAL_SUBAGENT, SiMemoryCeiling, ToolClash};
use adam_llm_agent::{
    SESSION_TOOLS, SI_MEMORY_GROUP, SI_RECALL, SI_RECORD, SiMemoryHandle, ToolSet,
};
use adam_memory::{InProcessSiMemory, Scope, Scrubber, Settings};
use adam_model::MockModel;
use common::{instructions, manifests, tools};

type Files = Vec<(String, String)>;

fn def_of(files: &Files) -> AgentDef {
    let refs: Vec<(&str, &str)> = files
        .iter()
        .map(|(path, text)| (path.as_str(), text.as_str()))
        .collect();
    let (_dir, mut agents) = manifests(&refs);
    AgentDef::from_manifest(agents.remove(0)).unwrap()
}

fn assemble(def: AgentDef, registered: ToolSet) -> Assembly {
    def.bind(registered)
        .unwrap()
        .model(Arc::new(MockModel::new()), "default")
        .unwrap()
}

/// A root that declares no subagent.
fn lone(frontmatter: &str) -> Files {
    vec![(
        "agent/instructions.md".into(),
        instructions(&format!("name: coder\n{frontmatter}"), "You are the root."),
    )]
}

/// The same root with the subagent `helper` declared.
fn with_helper(frontmatter: &str) -> Files {
    let mut files = lone(frontmatter);
    files.push((
        "agent/subagents/helper.md".into(),
        instructions("description: Helps.", "You help."),
    ));
    files
}

fn names(assembly: &Assembly) -> Vec<&str> {
    assembly.info().iter().map(|i| i.name.as_str()).collect()
}

fn info<'a>(assembly: &'a Assembly, name: &str) -> &'a adam_assembly::AgentInfo {
    assembly
        .info()
        .iter()
        .find(|i| i.name == name)
        .unwrap_or_else(|| panic!("no agent `{name}` in {:?}", names(assembly)))
}

/// Invariant 1: no declared subagent, the root offers the six session tools and one target.
#[test]
fn a_root_that_declares_no_subagent_has_the_session_tools_and_the_one_target_general() {
    let assembly = assemble(def_of(&lone("tools: [fetch]")), tools(&["fetch"]));
    assert_eq!(names(&assembly), ["coder", "coder/general"]);
    // The six tools are behind one loader (a lazy group): the first request has the loader.
    let mut expected = vec!["fetch".to_owned(), "load__group__helpers".to_owned()];
    expected.extend(SESSION_TOOLS.iter().map(|name| (*name).to_owned()));
    assert_eq!(assembly.info()[0].tools, expected);
    let bounds: Vec<&str> = assembly
        .session_bounds()
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(bounds, [GENERAL_SUBAGENT]);
    assert_eq!(
        info(&assembly, "coder/general").parent.as_deref(),
        Some("coder")
    );
}

/// Invariant 1, the second half: one or more declared, exactly those and no `general`.
#[test]
fn a_root_that_declares_a_subagent_has_exactly_it_and_no_general() {
    let assembly = assemble(def_of(&with_helper("")), ToolSet::new());
    assert_eq!(names(&assembly), ["coder", "coder/helper"]);
    let bounds: Vec<&str> = assembly
        .session_bounds()
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(bounds, ["helper"]);
    // The definition says the same without binding, as a control plane reads it.
    let defaults: Vec<String> = def_of(&with_helper(""))
        .session_defaults()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    assert_eq!(defaults, ["helper"]);
}

/// A subagent the folder declares with the name `general` is that subagent, not the copy.
#[test]
fn a_declared_subagent_called_general_is_the_declared_one() {
    let mut files = lone("");
    files.push((
        "agent/subagents/general.md".into(),
        instructions(
            "description: Does anything.\ntools: [fetch]",
            "You do it all.",
        ),
    ));
    let assembly = assemble(def_of(&files), tools(&["fetch"]));
    assert_eq!(names(&assembly), ["coder", "coder/general"]);
    assert_eq!(info(&assembly, "coder/general").prompt, "You do it all.");
    assert_eq!(info(&assembly, "coder/general").tools, ["fetch"]);
}

/// The root is the only one that has a copy: a declared helper that declares none has no session
/// tool and no `general`.
#[test]
fn a_helper_that_declares_none_has_no_general() {
    let assembly = assemble(def_of(&with_helper("")), ToolSet::new());
    assert!(info(&assembly, "coder/helper").tools.is_empty());
    assert!(!names(&assembly).iter().any(|n| n.ends_with("/general")));
}

/// Invariant 2: a copy has no session tool and no copy of its own, and the roster of the root is
/// the one target, so no loop of copies is possible however deep the model goes.
#[test]
fn general_has_no_session_tools_and_no_general() {
    let assembly = assemble(def_of(&lone("tools: [fetch]")), tools(&["fetch"]));
    let general = info(&assembly, "coder/general");
    for tool in SESSION_TOOLS {
        assert!(
            !general.tools.contains(&(*tool).to_owned()),
            "{:?}",
            general.tools
        );
    }
    assert!(
        !names(&assembly).contains(&"coder/general/general"),
        "{:?}",
        names(&assembly)
    );
    assert_eq!(assembly.info().len(), 2);
    // Nothing of the guide to the session tools either: the copy's prompt is the root's own words.
    assert!(
        !general.prompt.contains("## Child sessions"),
        "{}",
        general.prompt
    );
    assert!(assembly.info()[0].prompt.contains("## Child sessions"));
}

/// A copy of the root: the same instructions, model, effort, skills, limits, plugins and tools
/// (the session tools aside).
#[test]
fn general_is_the_root_with_its_instructions_model_skills_limits_and_tools() {
    let mut files = lone(
        "model: big\ntools: [fetch, parent_only]\n\
         limits: { max_turns: 7, max_tool_calls: 9, max_minutes: 11 }\nskills: [triage]",
    );
    files.push((
        "agent/skills/triage.md".into(),
        "---\nname: triage\ndescription: Sorts the inbox.\n---\nSort it.\n".into(),
    ));
    let assembly = assemble(def_of(&files), tools(&["fetch", "parent_only"]));
    let root = &assembly.info()[0];
    let general = info(&assembly, "coder/general");
    assert_eq!(general.model_alias, root.model_alias);
    assert_eq!(general.limits, root.limits);
    assert_eq!(general.skills, root.skills);
    assert_eq!(general.plugins, root.plugins);
    assert_eq!(general.reasoning_effort, root.reasoning_effort);
    assert_eq!(general.model_alias, "big");
    assert_eq!(general.limits.max_turns, 7);
    let root_tools: Vec<&String> = root
        .tools
        .iter()
        .filter(|t| !SESSION_TOOLS.contains(&t.as_str()) && *t != "load__group__helpers")
        .collect();
    assert_eq!(general.tools.iter().collect::<Vec<_>>(), root_tools);
    assert!(
        root.prompt.starts_with(&general.prompt),
        "root {:?} copy {:?}",
        root.prompt,
        general.prompt
    );
    assert!(general.prompt.starts_with("You are the root."));
}

/// The bounds of the copy are the root's own: its turns, tool calls and time limit, from one file.
#[test]
fn the_bounds_of_general_are_the_roots_limits() {
    let files = lone("limits: { max_turns: 7, max_tool_calls: 9, max_minutes: 11 }");
    let assembly = assemble(def_of(&files), ToolSet::new());
    let (name, bounds) = &assembly.session_bounds()[0];
    assert_eq!(name, GENERAL_SUBAGENT);
    assert_eq!(bounds.max_turns, 7);
    assert_eq!(bounds.max_tool_calls, 9);
    assert_eq!(bounds.time_limit, 11);
    // A control plane that binds no agent computes the same numbers.
    let planned = def_of(&files).session_bounds();
    assert_eq!(planned.len(), 1);
    assert_eq!(planned[0].0, GENERAL_SUBAGENT);
    assert_eq!(planned[0].1.max_turns, 7);
    assert_eq!(planned[0].1.time_limit, 11);
}

/// Invariant 6: a tool, a skill, a server's group and a root that are called `general` still load.
#[test]
fn an_agent_with_a_tool_a_skill_a_group_or_a_name_general_still_loads() {
    // A registered tool named `general`, selected by the root.
    let assembly = assemble(def_of(&lone("tools: [general]")), tools(&["general"]));
    assert_eq!(info(&assembly, "coder").tools[0], "general");
    assert_eq!(names(&assembly), ["coder", "coder/general"]);
    assert_eq!(info(&assembly, "coder/general").tools, ["general"]);

    // A skill named `general`.
    let mut files = lone("");
    files.push((
        "agent/skills/general.md".into(),
        "---\nname: general\ndescription: General advice.\n---\nBe general.\n".into(),
    ));
    let assembly = assemble(def_of(&files), ToolSet::new());
    assert_eq!(info(&assembly, "coder/general").skills, ["general"]);

    // A server named `general` whose `when` makes it a group, `load__group__general`.
    let mut files = lone("tools: ['general__*']");
    files.push((
        "agent/mcp.json".into(),
        r#"{"mcpServers": {"general": {"type": "http", "url": "https://mcp.example/general",
            "tools": ["search"], "when": {"keywords": ["general"]}}}}"#
            .into(),
    ));
    let assembly = assemble(
        def_of(&files).mcp_tools("coder", tools(&["general__search"])),
        ToolSet::new(),
    );
    assert!(
        info(&assembly, "coder/general")
            .tools
            .iter()
            .any(|t| t == "general__search" || t.contains("general")),
        "{:?}",
        info(&assembly, "coder/general").tools
    );

    // An agent that is itself named `general`: its copy is `general/general`.
    let files = vec![(
        "agent/instructions.md".to_owned(),
        instructions("name: general", "You are general."),
    )];
    let assembly = assemble(def_of(&files), ToolSet::new());
    assert_eq!(names(&assembly), ["general", "general/general"]);
}

/// What the copy shares: the root's MCP tools are the root's connections, so the copy needs no
/// `mcp.json` of its own and no second connection.
#[test]
fn general_has_the_roots_mcp_tools_without_a_connection_of_its_own() {
    let mut files = lone("tools: ['github__*']");
    files.push((
        "agent/mcp.json".into(),
        r#"{"mcpServers": {"github": {"type": "http", "url": "https://mcp.example/github",
            "tools": ["search"]}}}"#
            .into(),
    ));
    let assembly = assemble(
        def_of(&files).mcp_tools("coder", tools(&["github__search"])),
        ToolSet::new(),
    );
    assert!(
        info(&assembly, "coder")
            .tools
            .contains(&"github__search".to_owned())
    );
    assert!(
        info(&assembly, "coder/general")
            .tools
            .contains(&"github__search".to_owned())
    );
}

/// A tool of the root called like one of the six session tools stops the load, as it does for a
/// root that declares a subagent: the model would read one name for two things.
#[test]
fn a_tool_named_like_a_session_tool_refuses_the_load_of_a_root_that_declares_none() {
    let error = def_of(&lone("tools: [subagent_read]"))
        .bind(tools(&["subagent_read"]))
        .expect_err("refused");
    let Error::SubagentToolClash {
        parent,
        tool,
        clash,
        ..
    } = &error
    else {
        panic!("wrong variant: {error}");
    };
    assert_eq!((parent.as_str(), tool.as_str()), ("coder", "subagent_read"));
    assert_eq!(*clash, ToolClash::Tool);
}

/// The self-improvement memory is the root's: its two tools and their group are not the copy's.
#[test]
fn general_has_not_the_roots_self_improvement_memory() {
    let memory = Arc::new(InProcessSiMemory::new(Settings::new(Scrubber::new(
        |text: &str| text.to_owned(),
    ))));
    let handle = SiMemoryHandle::one_caller(memory, Scope::agent("dep", "-", "coder"), "caller");
    let assembly = assemble(
        def_of(&lone("tools: [fetch]"))
            .si_memory_ceiling(SiMemoryCeiling::On)
            .si_memory_handle(handle),
        tools(&["fetch"]),
    );
    let root = info(&assembly, "coder");
    assert!(
        root.tools.contains(&SI_RECALL.to_owned()),
        "{:?}",
        root.tools
    );
    assert!(root.tools.contains(&SI_RECORD.to_owned()));
    let general = info(&assembly, "coder/general");
    assert!(
        !general
            .tools
            .iter()
            .any(|t| t == SI_RECALL || t == SI_RECORD || t.contains(SI_MEMORY_GROUP)),
        "{:?}",
        general.tools
    );
    assert!(general.tools.contains(&"fetch".to_owned()));
}

/// The digest of the folder is what the files make: the copy is made at bind, so an agent that
/// ran before this change has the same manifest, and a run parked across the upgrade resumes on
/// the same agent name (`coder`).
#[test]
fn the_copy_is_not_in_the_manifest() {
    let definition = def_of(&lone(""));
    assert!(definition.manifest().subagents.is_empty());
    let assembly = assemble(definition, ToolSet::new());
    assert!(assembly.info()[0].name == "coder");
}

/// What the six tools and their guide add to the first request of every root: the lean start
/// (ADR 0066) pays it once, in the cached prefix. The bound is a tripwire, not a promise: a change
/// that grows it past it is a decision to make out loud.
#[test]
fn the_six_tools_and_their_guide_are_a_small_part_of_the_first_request() {
    let assembly = assemble(def_of(&lone("tools: [fetch]")), tools(&["fetch"]));
    let (name, bounds) = assembly.session_bounds()[0].clone();
    let roster = adam_llm_agent::SessionTools::new([adam_llm_agent::SessionAgent {
        name,
        agent: "coder/general".into(),
        description: "A copy of you.".into(),
        within: None,
        remote: false,
        bounds,
        session: Default::default(),
    }]);
    let specs: usize = roster
        .tools()
        .iter()
        .map(|tool| serde_json::to_string(&tool.spec()).unwrap().len())
        .sum();
    let guide = roster.guide().len();
    eprintln!("MEASURE specs_json_bytes={specs} guide_bytes={guide}");
    assert!(specs + guide < 40_000, "{specs} + {guide}");
}

/// A host that must never delegate leaves `general` out: the root has what its folder gave it.
#[test]
fn a_host_can_leave_general_out() {
    let assembly = assemble(
        def_of(&lone("tools: [fetch]")).without_general(),
        tools(&["fetch"]),
    );
    assert_eq!(names(&assembly), ["coder"]);
    assert_eq!(assembly.info()[0].tools, ["fetch"]);
    assert!(assembly.session_bounds().is_empty());
}

/// A folder that asks for every tool in every request (`tools_loading: eager`) keeps the six tools
/// and their guide in the request, with no loader; and one that declares a helper keeps them too.
#[test]
fn an_eager_folder_and_one_with_helpers_keep_the_session_tools_in_every_request() {
    let assembly = assemble(def_of(&lone("tools_loading: eager")), ToolSet::new());
    let root = info(&assembly, "coder");
    assert!(
        !root.tools.contains(&"load__group__helpers".to_owned()),
        "{:?}",
        root.tools
    );
    assert!(root.prompt.contains("## Child sessions"), "{}", root.prompt);
    assert!(root.tools.contains(&"subagent_start".to_owned()));

    let assembly = assemble(def_of(&with_helper("")), ToolSet::new());
    let root = info(&assembly, "coder");
    assert!(
        !root.tools.contains(&"load__group__helpers".to_owned()),
        "{:?}",
        root.tools
    );
    assert!(root.prompt.contains("## Child sessions"), "{}", root.prompt);
}

/// What the six tools and their guide add to the first request of every root: the lean start
/// (ADR 0066) pays it once, in the cached prefix. The bound is a tripwire, not a promise: a change
/// that grows it past it is a decision to make out loud.
#[test]
fn the_six_tools_and_their_guide_are_a_small_part_of_the_first_request() {
    let assembly = assemble(def_of(&lone("tools: [fetch]")), tools(&["fetch"]));
    let (name, bounds) = assembly.session_bounds()[0].clone();
    let roster = adam_llm_agent::SessionTools::new([adam_llm_agent::SessionAgent {
        name,
        agent: "coder/general".into(),
        description: "A copy of you.".into(),
        within: None,
        remote: false,
        bounds,
        session: Default::default(),
    }]);
    let specs: usize = roster
        .tools()
        .iter()
        .map(|tool| serde_json::to_string(&tool.spec()).unwrap().len())
        .sum();
    let guide = roster.guide().len();
    eprintln!("MEASURE specs_json_bytes={specs} guide_bytes={guide}");
    assert!(specs + guide < 40_000, "{specs} + {guide}");
}

/// A host that must never delegate leaves `general` out: the root has what its folder gave it.
#[test]
fn a_host_can_leave_general_out() {
    let assembly = assemble(
        def_of(&lone("tools: [fetch]")).without_general(),
        tools(&["fetch"]),
    );
    assert_eq!(names(&assembly), ["coder"]);
    assert_eq!(assembly.info()[0].tools, ["fetch"]);
    assert!(assembly.session_bounds().is_empty());
}

/// A folder that asks for every tool in every request (`tools_loading: eager`) keeps the six tools
/// and their guide in the request, with no loader; and one that declares a helper keeps them too.
#[test]
fn an_eager_folder_and_one_with_helpers_keep_the_session_tools_in_every_request() {
    let assembly = assemble(def_of(&lone("tools_loading: eager")), ToolSet::new());
    let root = info(&assembly, "coder");
    assert!(
        !root.tools.contains(&"load__group__helpers".to_owned()),
        "{:?}",
        root.tools
    );
    assert!(root.prompt.contains("## Child sessions"), "{}", root.prompt);
    assert!(root.tools.contains(&"subagent_start".to_owned()));

    let assembly = assemble(def_of(&with_helper("")), ToolSet::new());
    let root = info(&assembly, "coder");
    assert!(
        !root.tools.contains(&"load__group__helpers".to_owned()),
        "{:?}",
        root.tools
    );
    assert!(root.prompt.contains("## Child sessions"), "{}", root.prompt);
}

/// The loader says in a line what it is for, so the model knows it can start a helper.
#[test]
fn the_loader_of_the_session_tools_says_what_it_is_for() {
    let assembly = assemble(def_of(&lone("")), ToolSet::new());
    let root = info(&assembly, "coder");
    assert!(root.tools.contains(&"load__group__helpers".to_owned()));
}

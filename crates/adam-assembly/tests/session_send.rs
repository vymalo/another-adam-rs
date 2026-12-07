//! The folder's gate on session messaging (card C11, ANR-1725): an agent is offered the
//! `session_send` tool only when its `tools:` names it (or widens to `*`), so "the agent's folder
//! allows sending" is the folder's own list and nothing else.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_core::{DynStore, MemoryStore};
use adam_llm_agent::{SessionSend, ToolSet};
use adam_runtime::{Runtime, SessionInbox};
use adam_session_link::InProcessLink;
use common::{def, instructions, tools};

const INSTRUCTIONS: &str = "agent/instructions.md";

/// The root's tool names when the deployment registers `read_diff` and `session_send`.
fn bound(frontmatter: &str) -> Vec<String> {
    let store: DynStore = Arc::new(MemoryStore::new());
    let inbox = Arc::new(SessionInbox::new(
        Runtime::builder(store).build(),
        Arc::new(InProcessLink::new()),
    ));
    let registered: ToolSet = tools(&["read_diff"]).tool(SessionSend::new(inbox));
    def(&[(INSTRUCTIONS, &instructions(frontmatter, "Hi."))])
        .bind(registered)
        .expect("the folder binds")
        .tool_names()
}

#[test]
fn a_folder_offers_session_send_only_when_its_tools_name_it() {
    let narrowed = bound("name: coder\ntools: [read_diff]");
    assert!(narrowed.contains(&"read_diff".to_owned()), "{narrowed:?}");
    assert!(
        !narrowed.contains(&"session_send".to_owned()),
        "a folder that names its tools does not allow sending: {narrowed:?}"
    );

    let named = bound("name: coder\ntools: [read_diff, session_send]");
    assert!(
        named.contains(&"session_send".to_owned()),
        "a folder that names the tool allows sending: {named:?}"
    );

    let widened = bound("name: coder\ntools: \"*\"");
    assert!(
        widened.contains(&"session_send".to_owned()),
        "`*` offers what the deployment registered: {widened:?}"
    );

    // A root with no `tools:` gets everything registered, which is the same widening.
    let silent = bound("name: coder");
    assert!(
        silent.contains(&"session_send".to_owned()),
        "a root without `tools:` gets every registered tool: {silent:?}"
    );
}

//! `current_date:` of an agent's folder: a subagent takes its parent's, and the key reaches the
//! requests.
#![allow(clippy::unwrap_used, clippy::expect_used)] // integration tests assert by unwrapping

mod common;

use std::sync::Arc;

use adam_llm_agent::ToolSet;
use adam_model::MockModel;
use common::{def, instructions};

const INSTRUCTIONS: &str = "agent/instructions.md";

#[test]
fn the_key_is_in_the_info_and_a_subagent_takes_its_parents() {
    let told = |root: &str| -> Vec<(String, bool)> {
        def(&[
            (INSTRUCTIONS, &instructions(root, "Root.")),
            (
                "agent/subagents/helper.md",
                "---\nname: helper\ndescription: Helps.\n---\nHelp.\n",
            ),
            (
                "agent/subagents/timeless.md",
                "---\nname: timeless\ndescription: Helps.\ncurrent_date: false\n---\nHelp.\n",
            ),
        ])
        .bind(ToolSet::new())
        .unwrap()
        .model(Arc::new(MockModel::new()), "alias")
        .unwrap()
        .info()
        .iter()
        .map(|info| (info.name.clone(), info.current_date))
        .collect()
    };
    let named = |coder, helper| {
        vec![
            ("coder".to_owned(), coder),
            ("coder/helper".to_owned(), helper),
            ("coder/timeless".to_owned(), false),
        ]
    };
    assert_eq!(told("name: coder"), named(false, false));
    assert_eq!(told("name: coder\ncurrent_date: true"), named(true, true));
}

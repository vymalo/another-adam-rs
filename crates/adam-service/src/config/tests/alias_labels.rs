//! Which aliases lose their model metrics.

use super::*;

#[test]
fn an_alias_outside_the_label_alphabet_is_named() {
    // A gateway-style alias (a slash, an upper-case letter) is plausible and loses every
    // metric for that model; a dotted or dashed one is fine.
    assert_eq!(
        aliases_outside_labels([
            "gpt-5.3",
            "openrouter/claude-3.5",
            "Anthropic/Claude",
            "glm-5.3",
            "openrouter/claude-3.5",
        ]),
        vec!["Anthropic/Claude", "openrouter/claude-3.5"],
        "sorted, without duplicates, and only the ones a label cannot hold"
    );
}

#[test]
fn every_alias_in_the_alphabet_names_nothing() {
    assert!(aliases_outside_labels(["gpt-5.3", "glm-5.3", "a_b-c.d"]).is_empty());
}

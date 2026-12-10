//! Tests of the MCP settings.

use super::*;

fn settings(vars: &Vars) -> (McpSettings, Vec<String>) {
    let mut problems = Vec::new();
    let settings = McpSettings::parse(&lookup(vars), &mut problems);
    (settings, problems)
}

#[test]
fn the_flags_are_off_by_default_and_each_one_is_read() {
    let (s, problems) = settings(&HashMap::new());
    assert!(problems.is_empty());
    assert_eq!(s, McpSettings::default());
    let policy = s.policy();
    assert!(!policy.stdio_allowed());
    assert!(!policy.insecure_allowed());
    assert!(!policy.url_secrets_allowed());

    for (name, expected) in [
        ("MCP_ALLOW_STDIO", (true, false, false)),
        ("MCP_ALLOW_INSECURE", (false, true, false)),
        ("MCP_ALLOW_URL_VARS", (false, false, true)),
    ] {
        let (s, problems) = settings(&HashMap::from([(name, "true")]));
        assert!(problems.is_empty());
        assert_eq!(
            (s.allow_stdio, s.allow_insecure, s.allow_url_vars),
            expected
        );
        assert_eq!(s.thread_tools_max_call_secs, 3600);
        let policy = s.policy();
        assert_eq!(
            (
                policy.stdio_allowed(),
                policy.insecure_allowed(),
                policy.url_secrets_allowed()
            ),
            expected
        );
    }
}

#[test]
fn the_cap_on_a_thread_tools_call_is_an_hour_and_can_be_set() {
    let (s, problems) = settings(&HashMap::new());
    assert!(problems.is_empty());
    assert_eq!(s.thread_tools_max_call_secs, 3600);
    assert_eq!(
        s.policy().thread_tools_max_call_value(),
        std::time::Duration::from_secs(3600)
    );
    // Blank is unset; a number is read (spaces trimmed), at both ends of the range.
    for (value, secs) in [("", 3600), (" 900 ", 900), ("1", 1), ("86400", 86_400)] {
        let (s, problems) = settings(&HashMap::from([("THREAD_TOOLS_MAX_CALL_SECS", value)]));
        assert!(problems.is_empty(), "{value}: {problems:?}");
        assert_eq!(s.thread_tools_max_call_secs, secs, "{value}");
        assert_eq!(
            s.policy().thread_tools_max_call_value(),
            std::time::Duration::from_secs(secs)
        );
    }
}

#[test]
fn the_cap_on_what_the_files_may_ask_is_fifteen_minutes_and_can_be_set() {
    let (s, problems) = settings(&HashMap::new());
    assert!(problems.is_empty());
    assert_eq!(s.max_call_secs, 900);
    assert_eq!(
        s.policy().max_call_value(),
        std::time::Duration::from_secs(900)
    );
    for (value, secs) in [("", 900), (" 120 ", 120), ("1", 1), ("86400", 86_400)] {
        let (s, problems) = settings(&HashMap::from([("MCP_MAX_CALL_SECS", value)]));
        assert!(problems.is_empty(), "{value}: {problems:?}");
        assert_eq!(s.max_call_secs, secs, "{value}");
        assert_eq!(
            s.policy().max_call_value(),
            std::time::Duration::from_secs(secs)
        );
    }
    for bad in ["0", "86401", "-5", "a quarter hour", "1.5"] {
        let (s, problems) = settings(&HashMap::from([("MCP_MAX_CALL_SECS", bad)]));
        assert!(
            problems.iter().any(|p| p.starts_with("MCP_MAX_CALL_SECS")),
            "{bad}: {problems:?}"
        );
        assert_eq!(s.max_call_secs, 900, "{bad}");
    }
}

#[test]
fn a_bad_cap_names_the_variable_and_falls_back_to_the_default() {
    for bad in ["0", "86401", "-5", "an hour", "1.5"] {
        let (s, problems) = settings(&HashMap::from([("THREAD_TOOLS_MAX_CALL_SECS", bad)]));
        assert!(
            problems
                .iter()
                .any(|p| p.starts_with("THREAD_TOOLS_MAX_CALL_SECS")),
            "{bad}: {problems:?}"
        );
        assert_eq!(s.thread_tools_max_call_secs, 3600, "{bad}");
    }
}

#[test]
fn the_ca_file_is_read_into_the_policy_and_a_bad_one_is_a_problem() {
    let ca = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../adam-model-openai/tests/fixtures/test-ca.pem"
    );
    let (s, problems) = settings(&HashMap::from([("MCP_CA_FILE", ca)]));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(s.ca_roots.as_ref().map(adam_mcp::ExtraRoots::len), Some(1));
    assert_eq!(s.policy().roots().len(), 1);
    assert!(
        !s.policy().insecure_allowed(),
        "a CA is not a licence for plain http"
    );

    let (s, problems) = settings(&HashMap::new());
    assert!(problems.is_empty() && s.ca_roots.is_none());
    assert!(s.policy().roots().is_empty());

    let (s, problems) = settings(&HashMap::from([("MCP_CA_FILE", "/nonexistent/ca.pem")]));
    assert!(
        problems
            .iter()
            .any(|p| p.starts_with("MCP_CA_FILE \"/nonexistent/ca.pem\"")),
        "{problems:?}"
    );
    assert!(s.ca_roots.is_none());
}

#[test]
fn a_bad_flag_names_the_variable() {
    let vars: Vars = HashMap::from([
        ("MCP_ALLOW_STDIO", "sometimes"),
        ("MCP_ALLOW_INSECURE", "yes"),
        ("MCP_ALLOW_URL_VARS", "2"),
    ]);
    let (_, problems) = settings(&vars);
    for name in [
        "MCP_ALLOW_STDIO",
        "MCP_ALLOW_INSECURE",
        "MCP_ALLOW_URL_VARS",
    ] {
        assert!(
            problems
                .iter()
                .any(|p| p.starts_with(name) && p.contains("true or false")),
            "{name} missing from {problems:?}"
        );
    }
}

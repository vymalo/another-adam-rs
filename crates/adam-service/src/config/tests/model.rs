//! Tests of the model settings: wire, profiles, context window.

use super::*;

/// A retired signing variable is refused, naming it, on a worker and on a control plane; blank
/// is unset (ADR 0104).
#[test]
fn a_retired_signing_setting_is_refused() {
    for name in crate::keys::DEPRECATED_ALIASES
        .iter()
        .filter(|n| n.starts_with("TURN_") || n.starts_with("RUN_CERT_"))
    {
        let mut vars = model_vars();
        vars.insert(name, "x");
        let problems = model_problems_raw(&vars);
        assert!(
            problems
                .iter()
                .any(|p| p.starts_with(name) && p.contains("no longer signs model calls")),
            "{name}: {problems:?}"
        );
        let mut vars = with_role("control-plane");
        vars.insert(name, "x");
        let problems = problems_of(&vars);
        assert!(
            problems
                .iter()
                .any(|p| p.starts_with(name) && p.contains("no longer signs model calls")),
            "control plane, {name}: {problems:?}"
        );
    }
    // Blank is unset, and nothing set is no problem.
    let mut vars = model_vars();
    vars.insert("TURN_SIGNING_KEY_FILE", "  ");
    assert!(model_problems_raw(&vars).is_empty());
    assert!(model_problems_raw(&model_vars()).is_empty());
    assert!(parse(&with_role("control-plane")).is_ok());
}

#[test]
fn the_extra_body_is_a_json_object_or_a_startup_problem() {
    let mut vars = model_vars();
    // The chat wire's own list of members the runtime owns (the Responses one is below).
    vars.insert("MODEL_WIRE", "chat");
    // Unset, blank and `{}` add nothing.
    for none in [None, Some(""), Some("  "), Some("{}")] {
        if let Some(v) = none {
            vars.insert("MODEL_EXTRA_BODY", v);
        }
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{none:?}: {problems:?}");
        assert!(model.extra_body.is_none(), "{none:?}");
    }
    vars.insert(
        "MODEL_EXTRA_BODY",
        r#"{"reasoning_effort":"medium","chat_template_kwargs":{"enable_thinking":true}}"#,
    );
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    let extra = model.extra_body.as_ref().expect("an extra body");
    assert_eq!(extra["reasoning_effort"], "medium");
    // Its members show in `Debug`, its values do not.
    let shown = format!("{model:?}");
    assert!(shown.contains("reasoning_effort"), "{shown}");
    assert!(!shown.contains("medium"), "{shown}");
    model.client().expect("a usable client");

    // Not JSON, not an object, or a member the runtime owns: a problem that names the variable
    // and does not repeat the value.
    for bad in [
        "{oops",
        "[1]",
        "\"a string\"",
        "null",
        r#"{"model":"x"}"#,
        r#"{"stream":false}"#,
        r#"{"messages":[]}"#,
    ] {
        vars.insert("MODEL_EXTRA_BODY", bad);
        let (model, problems) = model_problems(&vars);
        assert_eq!(problems.len(), 1, "{bad}: {problems:?}");
        assert!(mentions(&problems, "MODEL_EXTRA_BODY"), "{problems:?}");
        assert!(!problems[0].contains("a string"), "{}", problems[0]);
        assert!(model.extra_body.is_none(), "{bad}");
    }
}

/// ADR 0097 decision 1 and 6: `MODEL_WIRE` is `responses` unset, `chat`, or a startup problem.
#[test]
fn model_wire_defaults_to_responses_and_names_only_built_wires() {
    let mut vars = model_vars();
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.wire, Wire::Responses);
    for (word, wire) in [
        ("responses", Wire::Responses),
        ("chat", Wire::Chat),
        (" chat ", Wire::Chat),
    ] {
        vars.insert("MODEL_WIRE", word);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{word:?}: {problems:?}");
        assert_eq!(model.wire, wire, "{word:?}");
    }
    vars.insert("MODEL_WIRE", "  ");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty() && model.wire == Wire::Responses);
    vars.insert("MODEL_WIRE", "anthropic");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.wire, Wire::Anthropic);
    for bad in ["grpc", "Responses", "chat-completions"] {
        vars.insert("MODEL_WIRE", bad);
        let (_, problems) = model_problems(&vars);
        assert!(
            mentions(&problems, "MODEL_WIRE must be"),
            "{bad}: {problems:?}"
        );
    }
}

/// A setting that only fits the chat wire is exit 78 on another one, never ignored.
#[test]
fn a_setting_for_the_chat_wire_alone_is_a_problem_on_responses() {
    for (name, value) in [
        ("MODEL_ECHO_REASONING", "reasoning_content"),
        ("MODEL_EXTRA_BODY", r#"{"reasoning_effort":"medium"}"#),
        ("MODEL_EXTRA_BODY", r#"{"max_tokens":5}"#),
        ("MODEL_EXTRA_BODY", r#"{"thinking":{"type":"enabled"}}"#),
        ("MODEL_EXTRA_BODY", r#"{"store":true}"#),
        ("MODEL_EXTRA_BODY", r#"{"input":[]}"#),
    ] {
        let mut vars = model_vars();
        vars.insert(name, value);
        let (_, problems) = model_problems(&vars);
        assert!(mentions(&problems, name), "{name}={value}: {problems:?}");
        // The same value is the chat wire's own (`store` and `input` mean nothing to it).
        vars.insert("MODEL_WIRE", "chat");
        let (_, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{name}={value} on chat: {problems:?}");
    }
    // A member of its own is welcome, and the level a profile declares still works.
    let mut vars = model_vars();
    vars.insert("MODEL_EXTRA_BODY", r#"{"prompt_cache_retention":"24h"}"#);
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(model.extra_body.is_some());
}

/// A profile's `thinking_budget` wire is a chat gateway's member; the effort-shaped words stay,
/// because a profile cannot declare levels without one.
#[test]
fn a_thinking_budget_profile_is_a_problem_on_responses_only() {
    let dir = tempfile::tempdir().expect("a temp dir");
    let file = dir.path().join("aliases.json");
    let profile = |wire: &str, extra: &str| {
        format!(
            r#"{{"profiles":{{"large":{{"reasoningWire":"{wire}","reasoningEfforts":["low","high"]{extra}}}}}}}"#
        )
    };
    let shown: &'static str = Box::leak(file.to_string_lossy().into_owned().into_boxed_str());
    for (wire, extra, on_responses_ok) in [
        ("reasoning_effort", "", true),
        ("reasoning_object", "", true),
        (
            "thinking_budget",
            r#","reasoningBudgets":{"low":1024,"high":8192}"#,
            false,
        ),
    ] {
        std::fs::write(&file, profile(wire, extra)).expect("the file");
        let mut vars = model_vars();
        vars.insert("MODEL_ALIASES_FILE", shown);
        let (_, problems) = model_problems(&vars);
        assert_eq!(problems.is_empty(), on_responses_ok, "{wire}: {problems:?}");
        vars.insert("MODEL_WIRE", "chat");
        let (_, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{wire} on chat: {problems:?}");
    }
}

/// `client()` builds the wire `MODEL_WIRE` names, and says which it is.
#[test]
fn the_client_speaks_the_wire_that_was_asked_for() {
    let mut vars = model_vars();
    for (word, wire) in [
        ("responses", Wire::Responses),
        ("chat", Wire::Chat),
        ("anthropic", Wire::Anthropic),
    ] {
        vars.insert("MODEL_WIRE", word);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        assert_eq!(model.client().expect("a usable client").wire(), wire);
    }
}

/// `MODEL_ANTHROPIC_AUTH` and `MODEL_ANTHROPIC_VERSION`: defaults, each value, a bad one, and a
/// problem on every other wire.
#[test]
fn the_anthropic_settings_parse_and_fit_their_wire_only() {
    let mut vars = model_vars();
    vars.insert("MODEL_WIRE", "anthropic");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.anthropic_auth, AuthStyle::ApiKey);
    assert_eq!(
        model.anthropic_version,
        adam_model_anthropic::DEFAULT_VERSION
    );
    for (word, style) in [
        ("x-api-key", AuthStyle::ApiKey),
        ("bearer", AuthStyle::Bearer),
    ] {
        vars.insert("MODEL_ANTHROPIC_AUTH", word);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{word}: {problems:?}");
        assert_eq!(model.anthropic_auth, style);
    }
    vars.insert("MODEL_ANTHROPIC_VERSION", "2099-01-01");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.anthropic_version, "2099-01-01");
    for (name, bad) in [
        ("MODEL_ANTHROPIC_AUTH", "basic"),
        ("MODEL_ANTHROPIC_AUTH", "Bearer"),
        ("MODEL_ANTHROPIC_VERSION", "2023 06"),
        ("MODEL_ANTHROPIC_VERSION", "a\r\nb"),
    ] {
        let mut vars = model_vars();
        vars.insert("MODEL_WIRE", "anthropic");
        vars.insert(name, bad);
        let (_, problems) = model_problems(&vars);
        assert!(mentions(&problems, name), "{name}={bad:?}: {problems:?}");
    }
    for wire in ["responses", "chat"] {
        for (name, value) in [
            ("MODEL_ANTHROPIC_AUTH", "bearer"),
            ("MODEL_ANTHROPIC_VERSION", "2023-06-01"),
        ] {
            let mut vars = model_vars();
            vars.insert("MODEL_WIRE", wire);
            vars.insert(name, value);
            let (_, problems) = model_problems(&vars);
            assert!(
                mentions(&problems, name) && problems[0].contains("only fits MODEL_WIRE=anthropic"),
                "{wire} {name}: {problems:?}"
            );
        }
    }
}

/// The chat-only settings are startup problems on the Messages wire too, and its own members
/// are not: `thinking` in the extra body and a `thinking_budget` profile are its shape.
#[test]
fn a_setting_for_another_wire_is_a_problem_on_anthropic() {
    for (name, value) in [
        ("MODEL_ECHO_REASONING", "reasoning_content"),
        ("MODEL_EXTRA_BODY", r#"{"reasoning_effort":"medium"}"#),
        ("MODEL_EXTRA_BODY", r#"{"max_tokens":5}"#),
        ("MODEL_EXTRA_BODY", r#"{"messages":[]}"#),
        ("MODEL_EXTRA_BODY", r#"{"stream_options":{}}"#),
    ] {
        let mut vars = model_vars();
        vars.insert("MODEL_WIRE", "anthropic");
        vars.insert(name, value);
        let (_, problems) = model_problems(&vars);
        assert!(mentions(&problems, name), "{name}={value}: {problems:?}");
    }
    let mut vars = model_vars();
    vars.insert("MODEL_WIRE", "anthropic");
    vars.insert("MODEL_EXTRA_BODY", r#"{"thinking":{"type":"adaptive"}}"#);
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(model.extra_body.is_some());
}

#[test]
fn model_prompt_cache_key_parses_off_and_conversation_only() {
    let mut vars = model_vars();
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(
        model.prompt_cache_key,
        PromptCacheKey::Off,
        "off by default"
    );
    for (value, want) in [
        ("off", PromptCacheKey::Off),
        (" conversation ", PromptCacheKey::Conversation),
        ("", PromptCacheKey::Off),
    ] {
        vars.insert("MODEL_PROMPT_CACHE_KEY", value);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{value:?}: {problems:?}");
        assert_eq!(model.prompt_cache_key, want, "{value:?}");
        model.client().expect("a usable client");
    }
    for bad in ["on", "true", "Conversation", "run", "conversation,off"] {
        vars.insert("MODEL_PROMPT_CACHE_KEY", bad);
        let (model, problems) = model_problems(&vars);
        assert_eq!(problems.len(), 1, "{bad}: {problems:?}");
        assert!(
            mentions(&problems, "MODEL_PROMPT_CACHE_KEY"),
            "{problems:?}"
        );
        assert_eq!(model.prompt_cache_key, PromptCacheKey::Off, "{bad}");
    }
}

#[test]
fn reasoning_is_echoed_only_when_asked_and_under_a_name_that_is_checked() {
    let mut vars = model_vars();
    vars.insert("MODEL_WIRE", "chat");
    assert_eq!(model_problems(&vars).0.echo_reasoning, None);
    for (value, want) in [
        ("reasoning_content", Some(ReasoningField::ReasoningContent)),
        ("reasoning", Some(ReasoningField::Reasoning)),
        ("false", None),
        ("off", None),
    ] {
        vars.insert("MODEL_ECHO_REASONING", value);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{value}: {problems:?}");
        assert_eq!(model.echo_reasoning, want, "{value}");
    }
    vars.insert("MODEL_ECHO_REASONING", "yes please");
    let (_, problems) = model_problems(&vars);
    assert!(mentions(&problems, "MODEL_ECHO_REASONING"), "{problems:?}");
}

#[test]
fn the_no_output_limit_warning_needs_a_file_and_a_missing_limit() {
    use std::collections::BTreeMap;

    use adam_model::ModelProfile;

    let alias = "large";
    let file = std::path::Path::new("/etc/adam/model-profiles.json");
    let empty = ModelProfiles::default();
    let no_limit = ModelProfiles {
        profiles: BTreeMap::from([(
            alias.to_owned(),
            ModelProfile {
                max_output_tokens: Some(64_000),
                ..ModelProfile::default()
            },
        )]),
        presets: BTreeMap::new(),
    };
    let limited = ModelProfiles {
        profiles: BTreeMap::from([(
            alias.to_owned(),
            ModelProfile {
                max_output_tokens_limit: Some(131_072),
                ..ModelProfile::default()
            },
        )]),
        presets: BTreeMap::new(),
    };
    assert!(
        warns_no_output_limit(Some(file), &empty, alias),
        "a file with no profile for the alias"
    );
    assert!(
        warns_no_output_limit(Some(file), &no_limit, alias),
        "a profile with no limit"
    );
    assert!(
        !warns_no_output_limit(Some(file), &limited, alias),
        "a declared limit"
    );
    assert!(
        !warns_no_output_limit(None, &empty, alias),
        "no file is an info, not a warning"
    );
    assert!(
        !warns_no_output_limit(Some(file), &empty, ""),
        "an unset MODEL is not warned about"
    );
}

#[test]
fn the_profiles_file_is_read_and_a_bad_one_names_the_file_and_the_key() {
    let dir = std::env::temp_dir().join(format!("adam-service-profiles-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("model-profiles.json");
    // The test's `Vars` holds `&'static str`: leak this one path for the test's lifetime.
    let shown: &'static str = Box::leak(file.display().to_string().into_boxed_str());
    let run = |text: Option<&str>| {
        let mut vars = model_vars();
        if let Some(text) = text {
            std::fs::write(&file, text).unwrap();
            vars.insert("MODEL_ALIASES_FILE", shown);
        }
        model_problems(&vars)
    };

    // Unset (or blank): no file, no profile.
    let (model, problems) = run(None);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.model_aliases_file, None);
    assert!(model.profiles.is_empty());
    let mut vars = model_vars();
    vars.insert("MODEL_ALIASES_FILE", "  ");
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert!(model.profiles.is_empty());

    // The ADR 0064 example: read, validated, and the path and the keys (never a value) in `Debug`.
    let good = r#"{
            "presets": { "quick": { "reasoningEffort": "low" } },
            "profiles": {
                "large-coder": {
                    "preset": "quick",
                    "reasoningEfforts": ["low", "medium", "high", "max"],
                    "reasoningWire": "reasoning_effort",
                    "maxOutputTokensLimit": 131072,
                    "contextWindow": 1000000
                },
                "small-chat": { "reasoningEfforts": [], "maxOutputTokensLimit": 65536 }
            }
        }"#;
    let (model, problems) = run(Some(good));
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.model_aliases_file.as_deref(), Some(file.as_path()));
    assert_eq!(model.profiles.profiles.len(), 2);
    assert_eq!(
        model
            .profiles
            .profile("large-coder")
            .and_then(|p| p.reasoning_efforts.as_ref())
            .map(Vec::len),
        Some(4)
    );
    let debug = format!("{model:?}");
    assert!(debug.contains(shown), "{debug}");
    assert!(
        debug.contains("large-coder") && debug.contains("small-chat"),
        "{debug}"
    );
    assert!(!debug.contains("131072"), "{debug}");
    // The client is given the profiles: it applies a model's wire and answers `profile`.
    use adam_model::ModelClient as _;
    let client = model.client().expect("a usable client");
    assert_eq!(
        client.profile("large-coder").and_then(|p| p.reasoning_wire),
        Some(adam_model::ReasoningWire::ReasoningEffort)
    );
    assert!(client.profile("small").is_none(), "an undeclared alias");

    // An unknown level names the file, the profile and the key, and the run is refused.
    let (model, problems) = run(Some(
        r#"{"profiles": {"gpt-x": {"reasoningEfforts": ["ultra"], "reasoningWire": "reasoning_effort"}}}"#,
    ));
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("MODEL_ALIASES_FILE"),
        "{problems:?}"
    );
    assert!(problems[0].contains(shown), "{problems:?}");
    assert!(problems[0].contains("gpt-x"), "{problems:?}");
    assert!(problems[0].contains("reasoningEfforts"), "{problems:?}");
    assert!(model.profiles.is_empty(), "a refused file leaves nothing");

    // A file that is not JSON, and a path that is not a file.
    let (_, problems) = run(Some("{oops"));
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains("not valid JSON"), "{problems:?}");
    let mut vars = model_vars();
    vars.insert("MODEL_ALIASES_FILE", "/definitely/not/here.json");
    let (model, problems) = model_problems(&vars);
    assert!(mentions(&problems, "MODEL_ALIASES_FILE"), "{problems:?}");
    assert!(model.profiles.is_empty());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_context_window_is_a_positive_count_for_the_models_alias() {
    use adam_model::ModelClient as _;
    let mut vars = model_vars();
    let (model, problems) = model_problems(&vars);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.context_window, None);
    let client = model.client().expect("a usable client");
    assert_eq!(client.context_window("large"), None);

    for (value, want) in [
        ("131072", 131_072),
        (" 8192 ", 8192),
        ("1", 1),
        ("9007199254740991", MAX_CONTEXT_WINDOW),
    ] {
        vars.insert("DEFAULT_MODEL_CONTEXT_WINDOW", value);
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{value}: {problems:?}");
        assert_eq!(model.context_window, Some(want), "{value}");
        assert!(format!("{model:?}").contains(&want.to_string()));
        // The client says it for the alias `MODEL` names, and for no other.
        let client = model.client().expect("a usable client");
        assert_eq!(client.context_window("large"), Some(want), "{value}");
        assert_eq!(client.context_window("small"), None);
        assert_eq!(client.provider(), Some("openai"));
    }
    // Blank is unset.
    vars.insert("DEFAULT_MODEL_CONTEXT_WINDOW", "  ");
    assert!(model_problems(&vars).1.is_empty());

    for bad in [
        "0",
        "-1",
        "128k",
        "1.5",
        "131072.0",
        "9007199254740992",
        "99999999999999999999999",
    ] {
        // The new variable and its deprecated alias are held to the same bound.
        for name in ["DEFAULT_MODEL_CONTEXT_WINDOW", "MODEL_CONTEXT_WINDOW"] {
            let mut vars = model_vars();
            vars.insert(name, bad);
            let (model, problems) = model_problems(&vars);
            assert_eq!(problems.len(), 1, "{name}={bad}: {problems:?}");
            assert!(problems[0].starts_with(name), "{problems:?}");
            assert_eq!(model.context_window, None, "{name}={bad}");
        }
    }
}

/// ADR 0088 decision 2: `MODEL_CONTEXT_WINDOW` is the deprecated alias of
/// `DEFAULT_MODEL_CONTEXT_WINDOW`: read only when that is unset, with one warning that names
/// the new variable; both set agree or are a problem naming both, never their values.
#[test]
fn model_context_window_is_a_deprecated_alias_of_default_model_context_window() {
    use adam_model::ModelClient as _;
    const DEPRECATION: &str = "a deprecated context window variable is set: rename it (ADR 0088)";
    let with = |pairs: &[(&'static str, &'static str)]| {
        let mut vars = model_vars();
        vars.extend(pairs.iter().copied());
        warnings_of(|| model_problems(&vars))
    };

    // The new variable alone: its value, no warning.
    let ((model, problems), logs) = with(&[("DEFAULT_MODEL_CONTEXT_WINDOW", "131072")]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.context_window, Some(131_072));
    assert!(!logs.contains("deprecated"), "{logs}");

    // The alias alone still works: its value, for the alias `MODEL` names, and one warning.
    let ((model, problems), logs) = with(&[("MODEL_CONTEXT_WINDOW", "65536")]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.context_window, Some(65_536));
    assert_eq!(logs.matches(DEPRECATION).count(), 1, "{logs}");
    assert!(
        logs.contains("MODEL_CONTEXT_WINDOW") && logs.contains("DEFAULT_MODEL_CONTEXT_WINDOW"),
        "the warning names the variable and the one to rename it to: {logs}"
    );
    let client = model.client().expect("a usable client");
    assert_eq!(client.context_window("large"), Some(65_536));
    assert_eq!(client.context_window("small"), None);

    // Both, equal (as numbers): the value, and the warning.
    let ((model, problems), logs) = with(&[
        ("DEFAULT_MODEL_CONTEXT_WINDOW", "131072"),
        ("MODEL_CONTEXT_WINDOW", " 131072 "),
    ]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.context_window, Some(131_072));
    assert_eq!(logs.matches(DEPRECATION).count(), 1, "{logs}");

    // Both, different: one problem naming both variables and neither value, and no window.
    let ((model, problems), _) = with(&[
        ("DEFAULT_MODEL_CONTEXT_WINDOW", "131072"),
        ("MODEL_CONTEXT_WINDOW", "65536"),
    ]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        mentions(&problems, "DEFAULT_MODEL_CONTEXT_WINDOW"),
        "{problems:?}"
    );
    assert!(
        problems[0].contains(" MODEL_CONTEXT_WINDOW"),
        "{problems:?}"
    );
    assert!(
        !problems[0].contains("131072") && !problems[0].contains("65536"),
        "{problems:?}"
    );
    assert_eq!(model.context_window, None);

    // Both, one of them invalid: that one's problem alone, not a conflict.
    let ((_, problems), _) = with(&[
        ("DEFAULT_MODEL_CONTEXT_WINDOW", "128k"),
        ("MODEL_CONTEXT_WINDOW", "65536"),
    ]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("DEFAULT_MODEL_CONTEXT_WINDOW must be"),
        "{problems:?}"
    );
    let ((_, problems), _) = with(&[
        ("DEFAULT_MODEL_CONTEXT_WINDOW", "131072"),
        ("MODEL_CONTEXT_WINDOW", "0"),
    ]);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(
        problems[0].starts_with("MODEL_CONTEXT_WINDOW must be"),
        "{problems:?}"
    );

    // A blank alias is unset: no warning.
    let ((model, problems), logs) = with(&[
        ("DEFAULT_MODEL_CONTEXT_WINDOW", "8192"),
        ("MODEL_CONTEXT_WINDOW", "  "),
    ]);
    assert!(problems.is_empty(), "{problems:?}");
    assert_eq!(model.context_window, Some(8192));
    assert!(!logs.contains("deprecated"), "{logs}");
}

/// ADR 0088 decision 1: a profile's `contextWindow` is its alias's window, over
/// `DEFAULT_MODEL_CONTEXT_WINDOW`, and an alias `MODEL` does not name (a subagent's) has its own.
#[test]
fn a_profiles_context_window_wins_over_default_model_context_window() {
    use adam_model::ModelClient as _;
    let dir = std::env::temp_dir().join(format!("adam-service-windows-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("model-profiles.json");
    let shown: &'static str = Box::leak(file.display().to_string().into_boxed_str());
    let client_with = |profiles: &str| {
        std::fs::write(&file, profiles).unwrap();
        let mut vars = model_vars();
        vars.insert("MODEL_ALIASES_FILE", shown);
        vars.insert("DEFAULT_MODEL_CONTEXT_WINDOW", "131072");
        let (model, problems) = model_problems(&vars);
        assert!(problems.is_empty(), "{problems:?}");
        model.client().expect("a usable client")
    };

    let client = client_with(
        r#"{"profiles": {"large": {"contextWindow": 400000}, "small": {"contextWindow": 64000}}}"#,
    );
    assert_eq!(
        client.context_window("large"),
        Some(400_000),
        "the profile wins"
    );
    assert_eq!(
        client.context_window("small"),
        Some(64_000),
        "another alias"
    );
    assert_eq!(client.context_window("other"), None, "nobody said");

    // A profile without a window leaves `DEFAULT_MODEL_CONTEXT_WINDOW` for its alias.
    let client = client_with(r#"{"profiles": {"large": {}}}"#);
    assert_eq!(client.context_window("large"), Some(131_072));

    // A window the loader refuses names the file, the profile and the key.
    std::fs::write(&file, r#"{"profiles": {"large": {"contextWindow": 0}}}"#).unwrap();
    let mut vars = model_vars();
    vars.insert("MODEL_ALIASES_FILE", shown);
    let (_, problems) = model_problems(&vars);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].contains(shown), "{problems:?}");
    assert!(problems[0].contains("contextWindow"), "{problems:?}");
    std::fs::remove_dir_all(&dir).unwrap();
}

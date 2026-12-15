//! Tests of the service settings: files, memory URL, limits, roles.

use super::*;

/// L1's default folder (ADR 0081, on by default): the first state directory that is set, with a
/// `memory` folder in it; a relative or blank value is not one.
#[test]
fn the_default_l1_folder_follows_the_state_directory() {
    use std::path::{Path, PathBuf};
    let dir = |vars: &[(&str, &str)], agent: Option<&Path>| {
        let vars: Vec<(String, String)> = vars
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect();
        default_si_memory_dir(
            &|name| vars.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()),
            agent,
        )
    };
    let agent = Path::new("/srv/agent");
    assert_eq!(
        dir(&[], Some(agent)),
        PathBuf::from("/srv/agent/.adam/memory"),
        "no variable: under the agent folder"
    );
    assert_eq!(
        dir(&[], None),
        PathBuf::from(".adam/memory"),
        "no agent folder: the working directory's"
    );
    assert_eq!(
        dir(&[("XDG_STATE_HOME", "/home/a/.local/state")], Some(agent)),
        PathBuf::from("/home/a/.local/state/adam/memory")
    );
    assert_eq!(
        dir(
            &[
                ("STATE_DIRECTORY", "/var/lib/adam:/var/lib/other"),
                ("XDG_STATE_HOME", "/home/a/.local/state"),
            ],
            Some(agent)
        ),
        PathBuf::from("/var/lib/adam/memory"),
        "systemd's wins, and its first entry"
    );
    for blank_or_relative in [
        &[("STATE_DIRECTORY", "  "), ("XDG_STATE_HOME", "state")][..],
        &[("STATE_DIRECTORY", "relative"), ("XDG_STATE_HOME", "")][..],
    ] {
        assert_eq!(
            dir(blank_or_relative, Some(agent)),
            PathBuf::from("/srv/agent/.adam/memory"),
            "{blank_or_relative:?}"
        );
    }
}

#[test]
fn a_file_variable_must_name_an_existing_file() {
    let dir = std::env::temp_dir().join(format!("adam-service-parse-file-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("mcp.json");
    std::fs::write(&file, "{}").unwrap();
    let file_text = file.display().to_string();
    let dir_text = dir.display().to_string();
    let run = |value: Option<&str>| {
        let mut problems = Vec::new();
        let get = |_: &str| value.map(str::to_owned);
        let found = parse_file(&get, "ADAM_EXTRA_MCP_FILE", &mut problems);
        (found, problems)
    };
    assert_eq!(run(None), (None, vec![]));
    assert_eq!(run(Some(&file_text)), (Some(file.clone()), vec![]));
    assert_eq!(run(Some(&format!("  {file_text} "))), (Some(file), vec![]));
    for bad in [dir_text.as_str(), "/definitely/not/here.json"] {
        let (found, problems) = run(Some(bad));
        assert_eq!(found, None);
        assert!(mentions(&problems, "ADAM_EXTRA_MCP_FILE"), "{problems:?}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// `MEMORY_URL` selects the L2 adapter by its scheme (ADR 0081 decisions 4 and 11): unset is
/// no L2 and L1 alone, each known scheme names its variant with the URL it carries, any other
/// scheme is a problem naming the variable, and `Debug` shows never the URL (it may carry a
/// password).
#[test]
fn memory_url_selects_the_adapter_its_scheme_names() {
    let run = |value: Option<&str>| {
        let mut problems = Vec::new();
        let get = |_: &str| value.map(str::to_owned);
        let found = parse_memory_url(&get, &mut problems);
        (found, problems)
    };
    assert_eq!(run(None), (None, Vec::new()), "unset is no L2");
    for (url, variant) in [
        ("mongodb://localhost:27017/adam", "Mongo"),
        ("mongodb+srv://cluster.example/adam", "Mongo"),
        ("postgres://localhost:5432/adam", "Postgres"),
        ("postgresql://localhost:5432/adam", "Postgres"),
        ("redis://localhost:6379", "Redis"),
        ("rediss://cache.example:6380/1", "Redis"),
    ] {
        let (found, problems) = run(Some(url));
        assert_eq!(problems, Vec::<String>::new(), "{url}");
        let store = found.unwrap_or_else(|| panic!("{url} parses"));
        let carried = match &store {
            MemoryStore::Mongo(u) | MemoryStore::Postgres(u) | MemoryStore::Redis(u) => u,
        };
        assert_eq!(carried, url, "{url}");
        assert_eq!(
            format!("{store:?}"),
            format!("MemoryStore::{variant}(<url>)"),
            "the URL never reaches a log"
        );
    }
    let (found, problems) = run(Some("memcached://localhost:11211"));
    assert_eq!(found, None);
    assert_eq!(problems.len(), 1, "{problems:?}");
    assert!(problems[0].starts_with("MEMORY_URL"), "{problems:?}");
}

#[test]
fn defaults_apply_and_tokens_are_split() {
    let c = parse(&full()).expect("valid");
    assert_eq!(c.role, Role::All);
    assert_eq!(c.listen_addr, "0.0.0.0:8080".parse().unwrap());
    let tokens: Vec<_> = c
        .a2a_bearer_tokens
        .iter()
        .map(|t| t.expose_secret().to_owned())
        .collect();
    assert_eq!(tokens, ["one", "two"]);
    assert_eq!(c.public_url.unwrap().as_str(), "http://agent.svc:8080/");
    assert_eq!(
        c.worker,
        Some(WorkerSettings {
            workers: 4,
            worker_id: None,
            max_parallel_tool_calls: 10,
            max_tool_calls_in_flight: 4,
            max_model_calls: 2,
            model_tokens_per_minute: None,
            max_processes: 4,
            max_git_processes: 2,
            command_memory_max: adam_budget::default_command_memory(total_ram()),
            command_cpu_max: parse_command_cpu(&|_: &str| None, &mut Vec::new()),
            max_run_continuations: 3,
        })
    );
}

/// The process pool and a command's limits (ADR 0065 slice 3): read like the other pools, and a
/// bad value is a problem naming the variable (exit 78), never a silent default.
#[test]
fn the_process_pool_and_command_limits_are_read_and_bounded() {
    let mut vars = full();
    vars.insert("MAX_PROCESSES", "8");
    vars.insert("MAX_GIT_PROCESSES", "3");
    vars.insert("COMMAND_MEMORY_MAX", "2GB");
    vars.insert("COMMAND_CPU_MAX", "1.5");
    let worker = parse(&vars).expect("valid").worker.expect("workers");
    assert_eq!(worker.max_processes, 8);
    assert_eq!(worker.max_git_processes, 3);
    assert_eq!(worker.command_memory_max, 2 * 1024 * 1024 * 1024);
    assert_eq!(worker.command_cpu_max, 1500);
    let budget = worker.budget();
    assert_eq!(budget.processes, 8);
    assert_eq!(budget.git, 3);
    assert_eq!(budget.command_memory, 2 * 1024 * 1024 * 1024);
    assert_eq!(budget.command_cpu, 1500);

    for (name, bad) in [
        ("MAX_PROCESSES", "0"),
        ("MAX_PROCESSES", "257"),
        ("MAX_PROCESSES", "many"),
        ("MAX_GIT_PROCESSES", "0"),
        ("MAX_GIT_PROCESSES", "65"),
        ("COMMAND_MEMORY_MAX", "1MB"),
        ("COMMAND_MEMORY_MAX", "lots"),
        ("COMMAND_CPU_MAX", "0"),
        ("COMMAND_CPU_MAX", "50m"),
        ("COMMAND_CPU_MAX", "fast"),
    ] {
        let mut vars = full();
        vars.insert(name, bad);
        assert!(mentions(&problems_of(&vars), name), "{name}={bad}");
    }
}

/// `DEFAULT_LOCALE` names the agent's default language: unset is none, a well-formed tag is
/// kept, a malformed one is a startup problem (exit 78), never a guessed language.
/// The pools of ADR 0065 slice 2: read from their variables, with a problem naming each one
/// that is out of range, never silently clamped.
#[test]
fn the_pool_variables_are_read_and_bounded() {
    let c = parse(&full()).expect("valid");
    let worker = c.worker.expect("the role runs workers");
    assert_eq!(worker.max_tool_calls_in_flight, 4);
    assert_eq!(worker.max_model_calls, 2);
    assert_eq!(worker.model_tokens_per_minute, None, "unset meters none");
    let budget = worker.budget();
    assert_eq!(budget.runs, 4, "WORKERS is the run ceiling");
    assert_eq!(budget.tool_calls, 4);
    assert_eq!(budget.model_calls, 2);
    assert_eq!(budget.tokens_per_minute, None);

    let mut vars = full();
    vars.insert("MAX_TOOL_CALLS_IN_FLIGHT", "16");
    vars.insert("MAX_MODEL_CALLS", "8");
    vars.insert("MODEL_TOKENS_PER_MINUTE", "20000");
    let worker = parse(&vars).expect("valid").worker.expect("workers");
    assert_eq!(worker.max_tool_calls_in_flight, 16);
    assert_eq!(worker.max_model_calls, 8);
    assert_eq!(worker.model_tokens_per_minute, Some(20_000));
    assert_eq!(worker.budget().tokens_per_minute, Some(20_000));

    for (name, bad) in [
        ("MAX_TOOL_CALLS_IN_FLIGHT", "0"),
        ("MAX_TOOL_CALLS_IN_FLIGHT", "257"),
        ("MAX_TOOL_CALLS_IN_FLIGHT", "many"),
        ("MAX_MODEL_CALLS", "0"),
        ("MAX_MODEL_CALLS", "65"),
        ("MAX_RUN_CONTINUATIONS", "21"),
        ("MAX_RUN_CONTINUATIONS", "-1"),
        ("MODEL_TOKENS_PER_MINUTE", "0"),
        ("MODEL_TOKENS_PER_MINUTE", "100000001"),
        ("MODEL_TOKENS_PER_MINUTE", "lots"),
    ] {
        let mut vars = full();
        vars.insert(name, bad);
        assert!(mentions(&problems_of(&vars), name), "{name}={bad}");
    }
    let mut vars = full();
    vars.insert("MAX_RUN_CONTINUATIONS", "0");
    let worker = parse(&vars).expect("valid").worker.expect("workers");
    assert_eq!(
        worker.max_run_continuations, 0,
        "0 never lets a hook keep a run going"
    );
    // A blank rate meters none, as an unset one does.
    let mut vars = full();
    vars.insert("MODEL_TOKENS_PER_MINUTE", "  ");
    assert_eq!(
        parse(&vars)
            .expect("valid")
            .worker
            .expect("workers")
            .model_tokens_per_minute,
        None
    );
}

#[test]
fn uploads_inline_max_bytes_is_a_size_in_range_or_a_startup_problem() {
    assert!(
        parse(&full())
            .expect("valid")
            .uploads_inline_max_bytes
            .is_none()
    );
    let mut vars = full();
    vars.insert("UPLOADS_INLINE_MAX_BYTES", "1048576");
    assert_eq!(
        parse(&vars).expect("valid").uploads_inline_max_bytes,
        Some(1_048_576)
    );
    // The ceiling itself is a threshold; one byte past it is not.
    vars.insert("UPLOADS_INLINE_MAX_BYTES", "268435456");
    assert_eq!(
        parse(&vars).expect("valid").uploads_inline_max_bytes,
        Some(268_435_456)
    );
    for bad in ["0", "-1", "ten", "1.5", "268435457"] {
        let mut vars = full();
        vars.insert("UPLOADS_INLINE_MAX_BYTES", bad);
        assert!(
            mentions(&problems_of(&vars), "UPLOADS_INLINE_MAX_BYTES"),
            "{bad:?}"
        );
    }
}

#[test]
fn default_locale_is_a_well_formed_tag_or_a_startup_problem() {
    assert!(parse(&full()).expect("valid").default_locale.is_none());
    let mut vars = full();
    vars.insert("DEFAULT_LOCALE", "fr-FR");
    let c = parse(&vars).expect("valid");
    assert_eq!(c.default_locale.expect("a tag").as_str(), "fr-FR");
    for bad in ["fr_CM", "not a tag", "x-private", "toolongsubtagxx"] {
        let mut vars = full();
        vars.insert("DEFAULT_LOCALE", bad);
        assert!(mentions(&problems_of(&vars), "DEFAULT_LOCALE"), "{bad:?}");
    }
}

/// `PERSON_*` (ADR 0072): the mode is off unless named, a mode that reads needs the issuer, the
/// audience and the key URL, and a malformed value stops the start naming its variable.
#[test]
fn the_person_settings_are_off_by_default_and_complete_or_a_startup_problem() {
    use adam_person::PersonMode;

    let none = parse(&full()).expect("valid").person;
    assert_eq!(none.mode, PersonMode::Off);
    assert!(!none.is_on() && !none.required && none.issuer.is_none());

    let with = |mode: &'static str| {
        let mut vars = full();
        vars.insert("PERSON_MODE", mode);
        vars.insert("PERSON_ISSUER", "https://orchestrator.example.test");
        vars.insert(
            "PERSON_AUDIENCE",
            "https://coder.example.test/.well-known/agent-card.json",
        );
        vars.insert(
            "PERSON_JWKS_URL",
            "https://orchestrator.example.test/identity/v1/jwks.json",
        );
        vars
    };
    let optional = parse(&with("optional")).expect("valid").person;
    assert_eq!(optional.mode, PersonMode::Optional);
    assert!(optional.is_on() && !optional.required);
    assert_eq!(
        optional.issuer.as_deref(),
        Some("https://orchestrator.example.test")
    );
    // `required` implies the card flag; `PERSON_REQUIRED` sets it for `optional` too.
    assert!(parse(&with("required")).expect("valid").person.required);
    let mut flagged = with("optional");
    flagged.insert("PERSON_REQUIRED", "true");
    assert!(parse(&flagged).expect("valid").person.required);

    // A mode that reads and a missing setting: the problem names it.
    for missing in ["PERSON_ISSUER", "PERSON_AUDIENCE", "PERSON_JWKS_URL"] {
        let mut vars = with("required");
        vars.remove(missing);
        let problems = problems_of(&vars);
        assert!(mentions(&problems, missing), "{missing}: {problems:?}");
    }
    // Malformed values, whatever the mode.
    for (name, bad) in [
        ("PERSON_MODE", "on"),
        ("PERSON_MODE", "Required"),
        ("PERSON_REQUIRED", "yes"),
        ("PERSON_ISSUER", "orchestrator.example.test"),
        ("PERSON_ISSUER", "https://orchestrator.example.test/"),
        ("PERSON_ISSUER", "ftp://orchestrator.example.test"),
        ("PERSON_ISSUER", "https://orchestrator.example.test/?a=b"),
        ("PERSON_AUDIENCE", "not a url"),
        ("PERSON_JWKS_URL", "file:///keys.json"),
        (
            "PERSON_JWKS_URL",
            "https://user:pw@orchestrator.example.test/keys",
        ),
    ] {
        let mut vars = with("optional");
        vars.insert(name, bad);
        assert!(mentions(&problems_of(&vars), name), "{name}={bad:?}");
    }
    // The flag with the mode off would promise a check nothing makes.
    let mut vars = full();
    vars.insert("PERSON_REQUIRED", "true");
    assert!(mentions(&problems_of(&vars), "PERSON_REQUIRED"));
}

/// `prompt-statement/v1` is listed exactly when the model calls send the headers: through the
/// injector (ADR 0104).
#[test]
fn the_prompt_statement_follows_model_auth_injector() {
    assert!(!parse(&full()).expect("valid").prompt_statement);
    for (auth, listed) in [("injector", true), ("Injector", true), ("key", false)] {
        let mut vars = full();
        vars.insert("MODEL_AUTH", auth);
        assert_eq!(
            parse(&vars).expect("valid").prompt_statement,
            listed,
            "{auth}"
        );
    }
}

/// The card lists `file-refs/v1` only where the model client can send a file by id: the
/// Responses wire, which is also the default.
#[test]
fn the_card_lists_file_refs_with_the_responses_wire() {
    assert!(
        parse(&full()).expect("valid").file_refs,
        "unset is responses"
    );
    for (wire, listed) in [("responses", true), ("chat", false)] {
        let mut vars = full();
        vars.insert("MODEL_WIRE", wire);
        assert_eq!(parse(&vars).expect("valid").file_refs, listed, "{wire}");
    }
}

/// `NOTIFY_LOCAL_ONLY` is a startup variable of every role (every role runs
/// the `notify` component), so a bad value is exit 78, not a late failure.
#[test]
fn notify_local_only_is_a_boolean_read_by_every_role() {
    let c = parse(&full()).expect("valid");
    assert!(!c.notify_local_only, "off by default");
    for (raw, want) in [
        ("true", true),
        ("TRUE", true),
        ("1", true),
        ("false", false),
        ("0", false),
    ] {
        let mut vars = full();
        vars.insert("NOTIFY_LOCAL_ONLY", raw);
        assert_eq!(
            parse(&vars).expect("valid").notify_local_only,
            want,
            "{raw:?}"
        );
    }
    // A control plane runs no workers, but it does run `notify`.
    let mut vars = with_role("control-plane");
    vars.insert("NOTIFY_LOCAL_ONLY", "true");
    assert!(parse(&vars).expect("valid").notify_local_only);
    let mut vars = full();
    vars.insert("NOTIFY_LOCAL_ONLY", "yes");
    assert!(mentions(&problems_of(&vars), "NOTIFY_LOCAL_ONLY"));
}

#[test]
fn every_problem_is_reported_at_once() {
    let problems = problems_of(&HashMap::new());
    for name in ["DATABASE_URL", "PUBLIC_URL", "A2A_BEARER_TOKENS"] {
        assert!(
            mentions(&problems, name),
            "{name} missing from {problems:?}"
        );
    }
    let mut vars = full();
    vars.insert("LISTEN_ADDR", "everywhere");
    vars.insert("WORKERS", "0");
    vars.insert("WORKER_ID", "a/b");
    vars.insert("PUBLIC_URL", "ftp://x");
    let problems = problems_of(&vars);
    for name in ["LISTEN_ADDR", "WORKERS", "WORKER_ID", "PUBLIC_URL"] {
        assert!(
            mentions(&problems, name),
            "{name} missing from {problems:?}"
        );
    }
}

#[test]
fn max_parallel_tool_calls_is_10_by_default_and_1_to_32() {
    let workers = |value: Option<&'static str>| {
        let mut vars = full();
        if let Some(value) = value {
            vars.insert("MAX_PARALLEL_TOOL_CALLS", value);
        }
        parse(&vars).map(|c| c.worker.unwrap().max_parallel_tool_calls)
    };
    assert_eq!(workers(None).unwrap(), 10);
    assert_eq!(workers(Some("  ")).unwrap(), 10, "blank is unset");
    assert_eq!(workers(Some("1")).unwrap(), 1);
    assert_eq!(workers(Some(" 32 ")).unwrap(), 32);
    for bad in ["0", "33", "x", "-1", "2.5"] {
        let problems = workers(Some(bad)).unwrap_err().problems;
        assert!(
            mentions(&problems, "MAX_PARALLEL_TOOL_CALLS"),
            "{bad}: {problems:?}"
        );
    }
}

#[test]
fn a_control_plane_does_not_validate_max_parallel_tool_calls() {
    let mut vars = with_role("control-plane");
    vars.insert("MAX_PARALLEL_TOOL_CALLS", "99");
    let config = parse(&vars).expect("a control plane does not read it");
    assert!(config.worker.is_none());
}

/// Every role reads `MAX_PARALLEL_TOOL_CALLS` for the bounds of a person's `start.config`
/// (ADR 0054, ANR-1093), so a control plane holds a `config` to what the workers' session
/// tools do. The roles that run workers still refuse a bad value; a control plane takes it as
/// the default and starts, as before.
#[test]
fn every_role_reads_max_parallel_for_the_session_bounds() {
    for role in ["all", "control-plane", "worker"] {
        let read = |value: Option<&'static str>| {
            let mut vars = with_role(role);
            if let Some(value) = value {
                vars.insert("MAX_PARALLEL_TOOL_CALLS", value);
            }
            parse(&vars).map(|c| c.sessions.max_parallel_tool_calls)
        };
        assert_eq!(read(None).unwrap(), 10, "{role}");
        assert_eq!(read(Some(" 4 ")).unwrap(), 4, "{role}");
        assert_eq!(read(Some("32")).unwrap(), 32, "{role}");
        for bad in ["0", "33", "x"] {
            match (role, read(Some(bad))) {
                ("control-plane", Ok(n)) => {
                    assert_eq!(n, 10, "{role}: {bad} is the default");
                }
                (_, Err(error)) => assert_eq!(
                    error
                        .problems
                        .iter()
                        .filter(|p| p.starts_with("MAX_PARALLEL_TOOL_CALLS"))
                        .count(),
                    1,
                    "{role}: {bad} is one problem, not two: {error:?}"
                ),
                (_, Ok(n)) => panic!("{role}: {bad} was read as {n}"),
            }
        }
    }
}

#[test]
fn session_settings_have_defaults_and_bounds() {
    let sessions = |pairs: &[(&'static str, &'static str)]| {
        let mut vars = full();
        for (k, v) in pairs {
            vars.insert(*k, *v);
        }
        parse(&vars).map(|c| c.sessions)
    };
    let d = sessions(&[]).unwrap();
    assert_eq!(d, SessionSettings::default());
    assert_eq!(
        (
            d.limits.max_open(),
            d.limits.max_working(),
            d.limits.max_rounds()
        ),
        (16, 4, 20)
    );
    assert_eq!(d.idle_ttl, Duration::from_secs(7 * 24 * 3600));
    assert_eq!(
        sessions(&[("SESSION_MAX_OPEN", "  ")]).unwrap(),
        d,
        "blank is unset"
    );

    let set = sessions(&[
        ("SESSION_MAX_OPEN", "100"),
        ("SESSION_MAX_WORKING", " 32 "),
        ("SESSION_MAX_ROUNDS", "200"),
        ("SESSION_IDLE_DAYS", "365"),
    ])
    .unwrap();
    assert_eq!(
        (
            set.limits.max_open(),
            set.limits.max_working(),
            set.limits.max_rounds()
        ),
        (100, 32, 200)
    );
    assert_eq!(set.idle_ttl, Duration::from_secs(365 * 24 * 3600));
    let low = sessions(&[
        ("SESSION_MAX_OPEN", "1"),
        ("SESSION_MAX_WORKING", "1"),
        ("SESSION_MAX_ROUNDS", "2"),
        ("SESSION_IDLE_DAYS", "1"),
    ])
    .unwrap();
    assert_eq!(low.idle_ttl, Duration::from_secs(24 * 3600));

    for (name, bad) in [
        ("SESSION_MAX_OPEN", "0"),
        ("SESSION_MAX_OPEN", "101"),
        ("SESSION_MAX_OPEN", "x"),
        ("SESSION_MAX_WORKING", "0"),
        ("SESSION_MAX_WORKING", "33"),
        ("SESSION_MAX_ROUNDS", "1"),
        ("SESSION_MAX_ROUNDS", "201"),
        ("SESSION_MAX_ROUNDS", "-1"),
        ("SESSION_IDLE_DAYS", "0"),
        ("SESSION_IDLE_DAYS", "366"),
        ("SESSION_IDLE_DAYS", "1.5"),
    ] {
        let problems = sessions(&[(name, bad)]).unwrap_err().problems;
        assert!(mentions(&problems, name), "{name}={bad}: {problems:?}");
    }
    // More working than open is one problem, naming both.
    let problems = sessions(&[("SESSION_MAX_OPEN", "3"), ("SESSION_MAX_WORKING", "5")])
        .unwrap_err()
        .problems;
    assert!(
        mentions(&problems, "SESSION_MAX_WORKING") && problems[0].contains("SESSION_MAX_OPEN"),
        "{problems:?}"
    );
    // The default working is cut to open when only open is set: no variable is blamed that the
    // operator never set.
    for open in ["2", "3"] {
        let c = sessions(&[("SESSION_MAX_OPEN", open)]).unwrap();
        let open: u32 = open.parse().unwrap();
        assert_eq!(
            (c.limits.max_open(), c.limits.max_working()),
            (open, open.min(4)),
            "SESSION_MAX_OPEN={open}"
        );
    }
    assert_eq!(
        sessions(&[("SESSION_MAX_OPEN", "9")])
            .unwrap()
            .limits
            .max_working(),
        4,
        "the default stands when open is larger"
    );
    // A bad open value is one problem, and says nothing of working.
    for bad in ["0", "101"] {
        let problems = sessions(&[("SESSION_MAX_OPEN", bad)]).unwrap_err().problems;
        assert_eq!(problems.len(), 1, "{bad}: {problems:?}");
        assert!(mentions(&problems, "SESSION_MAX_OPEN"), "{problems:?}");
    }
}

#[test]
fn a_control_plane_reads_the_session_settings() {
    // The front checks a person's start and reads the listing, so every role reads them.
    for role in Role::VALUES {
        let mut vars = with_role(role.as_str());
        vars.insert("SESSION_MAX_OPEN", "5");
        vars.insert("SESSION_MAX_WORKING", "2");
        vars.insert("SESSION_MAX_ROUNDS", "9");
        vars.insert("SESSION_IDLE_DAYS", "3");
        let c = parse(&vars).unwrap().sessions;
        assert_eq!(
            (
                c.limits.max_open(),
                c.limits.max_working(),
                c.limits.max_rounds()
            ),
            (5, 2, 9),
            "{role}"
        );
        assert_eq!(c.idle_ttl, Duration::from_secs(3 * 24 * 3600), "{role}");
        let mut bad = with_role(role.as_str());
        bad.insert("SESSION_IDLE_DAYS", "0");
        assert!(
            mentions(&problems_of(&bad), "SESSION_IDLE_DAYS"),
            "{role} does not stop at a bad value"
        );
    }
}

#[test]
fn the_role_defaults_to_all_and_each_value_parses() {
    // Blank counts as unset, like every other variable.
    assert_eq!(parse(&with_role("  ")).unwrap().role, Role::All);
    for role in Role::VALUES {
        assert_eq!(parse(&with_role(role.as_str())).unwrap().role, role);
    }
    // `adam_host` trims and ignores ASCII case.
    assert_eq!(
        parse(&with_role(" Control-Plane ")).unwrap().role,
        Role::ControlPlane
    );
}

#[test]
fn an_unknown_role_names_the_variable_and_the_accepted_values() {
    for bad in ["boss", "controlplane", "workers"] {
        let problems = problems_of(&with_role(bad));
        let problem = problems
            .iter()
            .find(|p| p.starts_with("ROLE"))
            .unwrap_or_else(|| panic!("{bad:?} accepted or misreported: {problems:?}"));
        assert!(problem.contains(&format!("{bad:?}")), "{problem}");
        for accepted in ["all", "control-plane", "worker"] {
            assert!(problem.contains(accepted), "{problem}");
        }
    }
}

/// `PERSON_LEASE_KEY_FILE` and `PERSON_LEASE_KEY` (ADR 0072, the access check): one of them, at least
/// 32 bytes, only with the mode on, and never printed.
#[test]
fn the_lease_key_is_one_secret_of_at_least_32_bytes_and_is_never_printed() {
    const KEY: &str = "lease-key-0123456789abcdef0123456789abcdef";
    let on = || {
        let mut vars = full();
        vars.insert("PERSON_MODE", "required");
        vars.insert("PERSON_ISSUER", "https://orchestrator.example.test");
        vars.insert(
            "PERSON_AUDIENCE",
            "https://coder.example.test/.well-known/agent-card.json",
        );
        vars.insert(
            "PERSON_JWKS_URL",
            "https://orchestrator.example.test/identity/v1/jwks.json",
        );
        vars
    };
    assert!(parse(&on()).expect("valid").person.lease_key.is_none());

    let mut direct = on();
    direct.insert("PERSON_LEASE_KEY", KEY);
    let person = parse(&direct).expect("valid").person;
    assert!(person.lease_key.is_some());
    assert!(!format!("{person:?}").contains(KEY), "Debug prints the key");

    // From a file, with the newline a mounted secret has.
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("lease-key");
    std::fs::write(&file, format!("{KEY}\n")).unwrap();
    let path: &'static str = Box::leak(file.display().to_string().into_boxed_str());
    let mut from_file = on();
    from_file.insert("PERSON_LEASE_KEY_FILE", path);
    assert_eq!(
        parse(&from_file).expect("valid").person.lease_key,
        parse(&direct).expect("valid").person.lease_key
    );

    // Both, a short key, a file that is not there, and a key with the mode off are startup problems.
    let mut both = from_file.clone();
    both.insert("PERSON_LEASE_KEY", KEY);
    assert!(mentions(&problems_of(&both), "PERSON_LEASE_KEY_FILE and"));
    let mut short = on();
    short.insert("PERSON_LEASE_KEY", "too-short");
    let problems = problems_of(&short);
    assert!(mentions(&problems, "PERSON_LEASE_KEY"), "{problems:?}");
    assert!(!problems.iter().any(|p| p.contains("too-short")));
    let mut missing = on();
    missing.insert("PERSON_LEASE_KEY_FILE", "/nonexistent/lease-key");
    assert!(mentions(&problems_of(&missing), "PERSON_LEASE_KEY_FILE"));
    let mut off = full();
    off.insert("PERSON_LEASE_KEY", KEY);
    let problems = problems_of(&off);
    assert!(
        problems.iter().any(|p| p.contains("needs PERSON_MODE")),
        "{problems:?}"
    );
    assert!(!problems.iter().any(|p| p.contains(KEY)));
}

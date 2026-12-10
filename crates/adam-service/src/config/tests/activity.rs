//! Tests of the activity listener, the front variables and the worker settings.

use super::*;

#[test]
fn the_activity_listener_is_off_unless_its_address_is_set() {
    let c = parse(&full()).expect("valid");
    assert!(c.activity.is_none(), "{:?}", c.activity);
    let mut vars = full();
    vars.insert("ACTIVITY_LISTEN_ADDR", "  ");
    assert!(parse(&vars).expect("blank is unset").activity.is_none());
}

#[test]
fn the_activity_listener_reads_its_address_and_its_own_tokens_on_every_role() {
    for role in ["all", "control-plane", "worker"] {
        let mut vars = with_role(role);
        vars.insert("ACTIVITY_LISTEN_ADDR", "0.0.0.0:8081");
        vars.insert("ACTIVITY_BEARER_TOKENS", " act-1 ,, act-2 ");
        let c = parse(&vars).unwrap_or_else(|e| panic!("{role}: {e}"));
        let activity = c.activity.as_ref().expect("on");
        assert_eq!(activity.listen_addr, "0.0.0.0:8081".parse().unwrap());
        let tokens: Vec<_> = activity
            .bearer_tokens
            .iter()
            .map(|t| t.expose_secret().to_owned())
            .collect();
        assert_eq!(tokens, ["act-1", "act-2"], "{role}");
        // Debug says how many, never which.
        let debug = format!("{c:?}");
        assert!(
            !debug.contains("act-1") && !debug.contains("act-2"),
            "{debug}"
        );
    }
}

/// Fail closed: an activity listener with no token of its own is a startup error (exit 78), it
/// never falls back to the A2A tokens or to serving anyone.
#[test]
fn an_activity_address_without_its_own_tokens_is_refused() {
    for role in ["all", "control-plane", "worker"] {
        let mut vars = with_role(role);
        vars.insert("ACTIVITY_LISTEN_ADDR", "0.0.0.0:8081");
        let problems = problems_of(&vars);
        let problem = problems
            .iter()
            .find(|p| p.starts_with("ACTIVITY_BEARER_TOKENS is required"))
            .unwrap_or_else(|| panic!("{role}: {problems:?}"));
        assert!(problem.contains("fail closed"), "{problem}");
        vars.insert("ACTIVITY_BEARER_TOKENS", " , ");
        assert!(
            problems_of(&vars)
                .iter()
                .any(|p| p == "ACTIVITY_BEARER_TOKENS has no usable token"),
            "{role}"
        );
    }
    let mut vars = full();
    vars.insert("ACTIVITY_LISTEN_ADDR", "0.0.0.0:8081");
    let error = parse(&vars).unwrap_err();
    assert_eq!(crate::exit_code(&error), 78);
}

#[test]
fn activity_tokens_without_an_address_are_refused() {
    let mut vars = full();
    vars.insert("ACTIVITY_BEARER_TOKENS", "act-1");
    let problems = problems_of(&vars);
    assert!(
            problems
                .iter()
                .any(|p| p
                    .starts_with("ACTIVITY_BEARER_TOKENS is set and ACTIVITY_LISTEN_ADDR is not")),
            "{problems:?}"
        );
}

/// A token in both lists would open A2A to the caller of the activity route (and the reverse):
/// refused, without saying which token.
#[test]
fn an_activity_token_that_is_also_an_a2a_token_is_refused() {
    let mut vars = full();
    vars.insert("ACTIVITY_LISTEN_ADDR", "0.0.0.0:8081");
    vars.insert("ACTIVITY_BEARER_TOKENS", "act-1,two");
    let problems = problems_of(&vars);
    let problem = problems
        .iter()
        .find(|p| p.starts_with("ACTIVITY_BEARER_TOKENS and A2A_BEARER_TOKENS share a token"))
        .unwrap_or_else(|| panic!("{problems:?}"));
    assert!(
        !problem.contains("two") && !problem.contains("act-1"),
        "{problem}"
    );
}

#[test]
fn the_activity_address_must_be_an_address_on_another_port() {
    for (listen, activity) in [
        ("0.0.0.0:8080", "0.0.0.0:8080"),
        ("0.0.0.0:8080", "127.0.0.1:8080"),
        ("127.0.0.1:8080", "0.0.0.0:8080"),
        ("[::]:8080", "127.0.0.1:8080"),
    ] {
        let mut vars = full();
        vars.insert("LISTEN_ADDR", listen);
        vars.insert("ACTIVITY_LISTEN_ADDR", activity);
        vars.insert("ACTIVITY_BEARER_TOKENS", "act-1");
        assert!(
            problems_of(&vars)
                .iter()
                .any(|p| p.starts_with("ACTIVITY_LISTEN_ADDR") && p.contains("LISTEN_ADDR")),
            "{listen} {activity}"
        );
    }
    // Another port, another address on the same port, and port 0 (a free port each) are fine.
    for (listen, activity) in [
        ("0.0.0.0:8080", "0.0.0.0:8081"),
        ("127.0.0.1:8080", "127.0.0.2:8080"),
        ("127.0.0.1:0", "127.0.0.1:0"),
    ] {
        let mut vars = full();
        vars.insert("LISTEN_ADDR", listen);
        vars.insert("ACTIVITY_LISTEN_ADDR", activity);
        vars.insert("ACTIVITY_BEARER_TOKENS", "act-1");
        assert!(parse(&vars).is_ok(), "{listen} {activity}");
    }
    let mut vars = full();
    vars.insert("ACTIVITY_LISTEN_ADDR", "everywhere");
    vars.insert("ACTIVITY_BEARER_TOKENS", "act-1");
    assert!(mentions(
        &problems_of(&vars),
        "ACTIVITY_LISTEN_ADDR is invalid"
    ));
}

#[test]
fn the_roles_that_serve_a2a_need_the_front_variables_and_fail_closed() {
    for role in ["all", "control-plane"] {
        let mut vars = with_role(role);
        vars.remove("A2A_BEARER_TOKENS");
        vars.remove("PUBLIC_URL");
        let problems = problems_of(&vars);
        for name in ["A2A_BEARER_TOKENS", "PUBLIC_URL"] {
            assert!(mentions(&problems, name), "{role}: {problems:?}");
        }
        // A blank list is no list.
        let mut vars = with_role(role);
        vars.insert("A2A_BEARER_TOKENS", " , ");
        assert!(mentions(&problems_of(&vars), "A2A_BEARER_TOKENS"), "{role}");
    }
}

#[test]
fn a_worker_needs_no_front_variables_and_a_control_plane_no_worker_ones() {
    let mut vars = with_role("worker");
    vars.remove("A2A_BEARER_TOKENS");
    vars.remove("PUBLIC_URL");
    let c = parse(&vars).expect("a worker serves no A2A");
    assert!(c.a2a_bearer_tokens.is_empty() && c.public_url.is_none());
    // What a role does not use is not validated: a chart may set it for all roles.
    vars.insert("PUBLIC_URL", "ftp://not-used");
    vars.insert("A2A_BEARER_TOKENS", " , ");
    assert!(parse(&vars).is_ok());

    let mut vars = with_role("control-plane");
    vars.insert("WORKERS", "0");
    vars.insert("WORKER_ID", "a/b");
    let c = parse(&vars).expect("a control plane steps no run");
    assert!(c.worker.is_none());
}

#[test]
fn the_worker_settings_are_some_exactly_when_the_role_runs_workers() {
    for role in Role::VALUES {
        let c = parse(&with_role(role.as_str())).unwrap();
        assert_eq!(c.worker.is_some(), role.runs_workers(), "{role}");
    }
}

#[test]
fn workers_and_the_worker_id_are_checked() {
    let mut vars = full();
    vars.insert("WORKERS", "8");
    vars.insert("WORKER_ID", " agent-0 ");
    let w = parse(&vars).unwrap().worker.unwrap();
    assert_eq!(w.workers, 8);
    assert_eq!(w.worker_id.as_deref(), Some("agent-0"));
    let options = w.options();
    assert_eq!(options.concurrency, 8);
    assert_eq!(options.worker_id.as_deref(), Some("agent-0"));

    let long = "x".repeat(128);
    assert!(is_worker_id(&long));
    for good in ["a", "coder-0", "adam.coder_1", "A-b_C.9"] {
        assert!(is_worker_id(good), "{good}");
    }
    for bad in [
        ".hidden",
        "..",
        "a/b",
        "a b",
        "pod:0",
        "ünï",
        "",
        &"x".repeat(129),
    ] {
        assert!(!is_worker_id(bad), "{bad:?}");
    }
    for (name, bad) in [("WORKERS", "0"), ("WORKERS", "many"), ("WORKER_ID", "a/b")] {
        let mut vars = full();
        vars.insert(name, bad);
        assert!(mentions(&problems_of(&vars), name), "{name}={bad}");
    }
}

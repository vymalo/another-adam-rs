//! `cargo xtask dev live-probe`: does each model wire of adam still work with a real model, from end to end?
//!
//! For each target it starts `adam-agent` on dev/agents/probe/agent and asks it over A2A for:
//!
//! * `text`: one plain turn;
//! * `tool`: a turn in which the model calls `plan_work` and answers with the result (two model calls);
//! * `image`: a turn with a small PNG, for a model that can see.
//!
//! Each must complete with words and report its tokens (`usage/v1`). It checks the format, never a model's cleverness: an
//! answer that does not name the colour of the picture is a note.
//!
//! A target that is not configured is skipped, with a line that says so:
//!
//! * `PROBE_ANTHROPIC_KEY`, `PROBE_ANTHROPIC_URL` (https://api.anthropic.com), `PROBE_ANTHROPIC_MODEL`
//!   (claude-haiku-5-5). Without a key there is no such target.
//! * `PROBE_OPENAI_URL`, `PROBE_OPENAI_MODEL`, `PROBE_OPENAI_KEY` (optional), `PROBE_OPENAI_VISION_MODEL` (without it no
//!   image turn), `PROBE_OPENAI_WIRE` (chat; a list of `chat` and `responses`, a target each).
//!
//! `PROBE_REQUIRE=1` makes a run with no target fail. Other variables: `ADAM_AGENT_BIN`, `PROBE_PORT` (18480), `TIMEOUT` (180, for one turn),
//! `GITHUB_STEP_SUMMARY` (gets a table). The agent gets the key in its environment, without the `PROBE_*` variables, and
//! nothing prints it.
//!
//! On the mocks, for nothing: docs/how-to/testing/live-probe-offline-and-ci.md.

use std::io::Write;
use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use super::a2a::{Agent, COMPLETED, Events, add_part, fresh_id, head, message, seconds, uri};
use super::e2e::wait_for_card;
use super::usage::{calls, tokens};
use crate::afterwards::Server;
use crate::util::{Cmd, TempDir, env_or, root, which};

const FOLDER: &str = "dev/agents/probe/agent";
/// A red square of 48 pixels.
const RED: &str = "iVBORw0KGgoAAAANSUhEUgAAADAAAAAwCAIAAADYYG7QAAAANklEQVR42u3OQQ0AAAgAoetfWls4H2wEoKlXEhISEhISEhISEhISEhISEhISEhISEhISEhK6s98T93mKDkyKAAAAAElFTkSuQmCC";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Turn {
    Text,
    Tool,
    Image,
}

impl Turn {
    fn name(self) -> &'static str {
        match self {
            Turn::Text => "text",
            Turn::Tool => "tool",
            Turn::Image => "image",
        }
    }

    fn message(self) -> Value {
        let words = match self {
            Turn::Text => "Reply with one short sentence about what a durable agent is.",
            Turn::Tool => {
                "Call the plan_work tool once with the single item \"probe\", then reply with one short sentence."
            }
            Turn::Image => "What colour fills this image? Answer in one word.",
        };
        let mut message = message("probe", words);
        if self == Turn::Image {
            let part = json!({"raw": RED, "mediaType": "image/png", "filename": "red.png"});
            add_part(&mut message, part);
        }
        message
    }
}

/// One agent to start, and what to ask it.
#[derive(Debug, PartialEq)]
struct Target {
    name: String,
    wire: String,
    url: String,
    key: String,
    model: String,
    turns: Vec<Turn>,
}

/// The targets, and the ones that are skipped with the reason.
type Plan = (Vec<Target>, Vec<(String, &'static str)>);

fn plan(var: impl Fn(&str) -> String) -> Result<Plan> {
    let (mut targets, mut skipped) = (Vec::new(), Vec::new());
    let or = |name: &str, default: &str| {
        Some(var(name))
            .filter(|v| !v.is_empty())
            .unwrap_or(default.into())
    };

    let key = var("PROBE_ANTHROPIC_KEY");
    if key.is_empty() {
        skipped.push(("anthropic".into(), "PROBE_ANTHROPIC_KEY is not set"));
    } else {
        let url = or("PROBE_ANTHROPIC_URL", "https://api.anthropic.com");
        let url = url.trim_end_matches('/').trim_end_matches("/v1");
        targets.push(Target {
            name: "anthropic".into(),
            wire: "anthropic".into(),
            url: format!("{url}/v1"),
            key,
            model: or("PROBE_ANTHROPIC_MODEL", "claude-haiku-5-5"),
            turns: vec![Turn::Text, Turn::Tool, Turn::Image],
        });
    }

    let (url, model) = (var("PROBE_OPENAI_URL"), var("PROBE_OPENAI_MODEL"));
    if url.is_empty() || model.is_empty() {
        skipped.push((
            "openai".into(),
            "PROBE_OPENAI_URL or PROBE_OPENAI_MODEL is not set",
        ));
        return Ok((targets, skipped));
    }
    let vision = var("PROBE_OPENAI_VISION_MODEL");
    for wire in or("PROBE_OPENAI_WIRE", "chat")
        .split([',', ' '])
        .filter(|w| !w.is_empty())
    {
        if !matches!(wire, "chat" | "responses") {
            bail!("PROBE_OPENAI_WIRE has '{wire}': use chat and responses");
        }
        let name = format!("openai-{wire}");
        let target = |model: &str, turns: &[Turn]| Target {
            name: name.clone(),
            wire: wire.into(),
            url: url.trim_end_matches('/').into(),
            key: var("PROBE_OPENAI_KEY"),
            model: model.into(),
            turns: turns.into(),
        };
        if vision == model {
            targets.push(target(&model, &[Turn::Text, Turn::Tool, Turn::Image]));
            continue;
        }
        targets.push(target(&model, &[Turn::Text, Turn::Tool]));
        if vision.is_empty() {
            skipped.push((
                format!("{name} image"),
                "PROBE_OPENAI_VISION_MODEL is not set",
            ));
        } else {
            targets.push(target(&vision, &[Turn::Image]));
        }
    }
    Ok((targets, skipped))
}

/// What a turn cost, in calls and tokens.
#[derive(Debug, Default, PartialEq)]
struct Cost {
    calls: usize,
    input: u64,
    output: u64,
}

impl std::fmt::Display for Cost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            calls,
            input,
            output,
        } = self;
        write!(f, "{calls} call(s), {input} tokens in, {output} out")
    }
}

/// The turn completed with words and reported its tokens, and a tool turn has a finished step of the tool.
fn check(turn: Turn, events: &Events) -> Result<Cost> {
    let state = events.last_state().unwrap_or("with no state");
    let answer = events.words(COMPLETED);
    if state != COMPLETED {
        bail!(
            "the task ended {state}: {}",
            head(&events.words(state), 300)
        );
    }
    if answer.trim().is_empty() {
        bail!("the task completed with an empty answer");
    }
    let calls = calls(events);
    let sum = |name: &str| calls.iter().filter_map(|c| tokens(c, name)).sum();
    let cost = Cost {
        calls: calls.len(),
        input: sum("inputTokens"),
        output: sum("outputTokens"),
    };
    let least = if turn == Turn::Tool { 2 } else { 1 };
    if cost.calls < least || cost.input == 0 || cost.output == 0 {
        bail!("adam reported {cost}, want at least {least} call(s), with tokens in and out");
    }
    // `plan_work` is "Write the plan" to a person.
    if turn == Turn::Tool && !events.lines().contains(&"Write the plan: done") {
        bail!("no finished plan_work step: the model did not call it, or it failed");
    }
    Ok(cost)
}

/// The agent's program: `ADAM_AGENT_BIN`, or the one on PATH, or the one this repository built.
fn binary() -> Result<PathBuf> {
    let named = env_or("ADAM_AGENT_BIN", "");
    if !named.is_empty() {
        let path = root().join(named);
        if !path.is_file() {
            bail!("ADAM_AGENT_BIN names no file: {}", path.display());
        }
        return Ok(path);
    }
    if which("adam-agent") {
        return Ok("adam-agent".into());
    }
    let built = ["release", "debug"].map(|p| root().join("target").join(p).join("adam-agent"));
    let built = built.into_iter().find(|p| p.is_file());
    built.context("no adam-agent: set ADAM_AGENT_BIN or run: cargo build -p adam-agent")
}

/// The agent of a target on this port, with its files in `work`.
fn start(target: &Target, port: u16, work: &TempDir, timeout: u64) -> Result<(Server, Agent)> {
    let token = fresh_id("probe-token");
    let modalities = if target.turns.contains(&Turn::Image) {
        "text,image"
    } else {
        "text"
    };
    let url = format!("http://127.0.0.1:{port}");
    let mut cmd = Cmd::new(binary()?)
        .env("ADAM_AGENT_DIR", FOLDER)
        .env(
            "DATABASE_URL",
            format!("sqlite://{}/agent.db", work.path().display()),
        )
        .env("LISTEN_ADDR", format!("127.0.0.1:{port}"))
        .env("PUBLIC_URL", format!("{url}/"))
        .env("A2A_BEARER_TOKENS", &token)
        .env("A2A_BINDINGS", "standard")
        .env("MODEL_WIRE", &target.wire)
        .env("MODEL_BASE_URL", &target.url)
        .env("MODEL_API_KEY", &target.key)
        .env("MODEL", &target.model)
        .env("MODEL_INPUT_MODALITIES", modalities)
        .command();
    for (name, _) in std::env::vars_os() {
        // The chat agent refuses to start with a GitHub token.
        if name == "GITHUB_TOKEN" || name.to_string_lossy().starts_with("PROBE_") {
            cmd.env_remove(name);
        }
    }
    let log = work.path().join("agent.log");
    let mut server = Server::start(&mut cmd, &log)?;
    let agent = Agent::new(&url, &token, timeout)?.activating(&[uri::USAGE]);
    wait_for_card(&agent, &mut server, &log, 60)?;
    Ok((server, agent))
}

pub fn run() -> Result<()> {
    let (targets, skipped) = plan(|name| std::env::var(name).unwrap_or_default())?;
    let timeout = seconds("TIMEOUT", 180)?;
    let mut port: u16 = env_or("PROBE_PORT", "18480")
        .parse()
        .context("PROBE_PORT")?;
    let mut rows = Vec::new();
    let (mut passed, mut failed) = (0, 0);
    for target in &targets {
        let Target { name, model, .. } = target;
        println!("{name}: model {model}, wire {}", target.wire);
        port += 1;
        let work = TempDir::new("probe")?;
        let (_server, agent) = match start(target, port, &work, timeout) {
            Ok(started) => started,
            Err(e) => {
                failed += target.turns.len();
                println!("FAIL {name}: {e:#}");
                rows.push(format!("| {name} | {model} | | FAIL | | | did not start |"));
                continue;
            }
        };
        for turn in &target.turns {
            let what = turn.name();
            let (events, problems) = agent.stream(&turn.message())?;
            let result = match problems.is_empty() {
                true => check(*turn, &events),
                false => Err(anyhow::anyhow!(problems.join("; "))),
            };
            let (verdict, cost) = match result {
                Ok(cost) => {
                    passed += 1;
                    let answer = events.words(COMPLETED).replace('\n', " ");
                    println!("ok   {name} {what}: {cost}, \"{}\"", head(&answer, 80));
                    if *turn == Turn::Image && !answer.to_lowercase().contains("red") {
                        println!(
                            "note {name} {what}: the answer does not say red (the model's doing, not the wire's)"
                        );
                    }
                    ("pass", cost)
                }
                Err(e) => {
                    failed += 1;
                    println!("FAIL {name} {what}: {e:#}");
                    ("FAIL", Cost::default())
                }
            };
            rows.push(format!(
                "| {name} | {model} | {what} | {verdict} | {} | {} | {} |",
                cost.calls, cost.input, cost.output
            ));
        }
    }
    for (name, why) in &skipped {
        println!("skipped {name}: {why}");
        rows.push(format!("| {name} | | | skipped | | | {why} |"));
    }
    let total = format!(
        "{passed} passed, {failed} failed, {} skipped",
        skipped.len()
    );
    println!("\nlive probe: {total}");
    summarize(&rows, &total)?;
    if failed > 0 {
        bail!("the live probe failed");
    }
    if targets.is_empty() {
        let none = "no target is configured: set PROBE_ANTHROPIC_KEY, or PROBE_OPENAI_URL and PROBE_OPENAI_MODEL";
        if !env_or("PROBE_REQUIRE", "").is_empty() {
            bail!(none);
        }
        println!("{none}");
    }
    Ok(())
}

fn summarize(rows: &[String], total: &str) -> Result<()> {
    let path = env_or("GITHUB_STEP_SUMMARY", "");
    if path.is_empty() {
        return Ok(());
    }
    let file = std::fs::OpenOptions::new()
        .append(true)
        .create(true)
        .open(&path);
    let mut file = file.with_context(|| format!("open {path}"))?;
    let head = "| target | model | turn | result | calls | in | out / note |\n|---|---|---|---|---|---|---|";
    writeln!(
        file,
        "### Live model probe\n\n{head}\n{}\n\n{total}.",
        rows.join("\n")
    )
    .with_context(|| format!("write {path}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan_of(vars: &[(&str, &str)]) -> Result<Plan> {
        plan(|name| {
            let set = vars.iter().find(|(n, _)| *n == name);
            set.map_or(String::new(), |(_, v)| v.to_string())
        })
    }

    #[test]
    fn a_target_needs_its_variables() {
        let (targets, skipped) = plan_of(&[]).unwrap();
        assert!(targets.is_empty() && skipped.len() == 2);
        for url in [
            "http://mock",
            "http://mock/",
            "http://mock/v1",
            "http://mock/v1/",
        ] {
            let (targets, _) =
                plan_of(&[("PROBE_ANTHROPIC_KEY", "k"), ("PROBE_ANTHROPIC_URL", url)]).unwrap();
            assert_eq!(targets[0].url, "http://mock/v1");
        }
    }

    #[test]
    fn each_wire_is_a_target_and_another_vision_model_is_one_more() {
        let turns = |vision: &str| {
            let vars = [
                ("PROBE_OPENAI_URL", "http://m/v1"),
                ("PROBE_OPENAI_MODEL", "m"),
                ("PROBE_OPENAI_WIRE", "chat,responses"),
                ("PROBE_OPENAI_VISION_MODEL", vision),
            ];
            let (targets, skipped) = plan_of(&vars).unwrap();
            let turns: Vec<_> = targets
                .iter()
                .map(|t| (t.model.clone(), t.turns.len()))
                .collect();
            (turns, skipped.len())
        };
        let (m, v) = (|n| ("m".to_string(), n), || ("v".to_string(), 1));
        assert_eq!(turns("m"), (vec![m(3), m(3)], 1));
        assert_eq!(turns("v"), (vec![m(2), v(), m(2), v()], 1));
        assert_eq!(turns(""), (vec![m(2), m(2)], 3));
        let bad = [
            ("PROBE_OPENAI_URL", "u"),
            ("PROBE_OPENAI_MODEL", "m"),
            ("PROBE_OPENAI_WIRE", "soap"),
        ];
        assert!(plan_of(&bad).is_err());
    }

    fn events(steps: &[&str], calls: usize, answer: &str) -> Events {
        let update = |update: Value| json!({"result": {"statusUpdate": update}});
        let status = |state: &str, words: &str| json!({"state": state, "message": {"parts": [{"text": words}]}});
        let call = json!({"call": "c", "inputTokens": 10.0, "outputTokens": 2.0});
        let steps = steps
            .iter()
            .map(|s| update(json!({"status": status("TASK_STATE_WORKING", s)})));
        let calls = (0..calls).map(|_| update(json!({"metadata": {uri::USAGE: call}})));
        let end = update(json!({"status": status(COMPLETED, answer)}));
        Events(steps.chain(calls).chain([end]).collect())
    }

    #[test]
    fn a_turn_needs_words_tokens_and_its_tool() {
        let cost = check(Turn::Text, &events(&[], 1, "hi")).unwrap();
        assert_eq!(
            cost,
            Cost {
                calls: 1,
                input: 10,
                output: 2
            }
        );
        assert!(check(Turn::Text, &events(&[], 1, " ")).is_err());
        assert!(check(Turn::Text, &events(&[], 0, "hi")).is_err());
        let done = ["Write the plan", "Write the plan: done"];
        assert!(check(Turn::Tool, &events(&done, 2, "hi")).is_ok());
        assert!(check(Turn::Tool, &events(&done, 1, "hi")).is_err());
        assert!(check(Turn::Tool, &events(&done[..1], 2, "hi")).is_err());
        assert!(check(Turn::Text, &Events::default()).is_err());
    }
}

//! The bounds of a session on one of the root's subagents ([ADR 0054] decisions 2 and 3), made
//! from the folder and the deployment's settings alone.
//!
//! **One function, two callers.** [`Assembly::session_bounds`](crate::Assembly::session_bounds)
//! (the session tools' bounds, which a worker holds a `subagent_start` to) and
//! [`AgentDef::session_bounds`](crate::AgentDef::session_bounds) (the bounds a process that binds
//! no agent, the control plane of a split deployment, holds a person's `start.config` to) both
//! call [`bounds_of`], so the two agree on every number. **They do not agree on tool names**: a worker
//! knows the names of the tools it binds (`tools`, and whether they are every tool, `tools_complete`)
//! and a control plane, which binds no agent, knows none, so it checks the shape of a
//! `tools` or `deny_tools` entry only. It reads the root's manifest, the roster
//! ([`SessionTarget`]) and three settings of the deployment: `MAX_PARALLEL_TOOL_CALLS`, the root's
//! effective `max_session_rounds` and nothing else. It is pure: no model, no I/O.
//!
//! What it does **not** know is the model's window (a fact of the model alias): `context_window`
//! is `None` for every caller, and `SessionBounds::admit` then applies only the floor. The
//! ceiling is enforced where the run is, by the minimum with the model's window
//! (`effective_window` in `adam-llm-agent`). So a control plane and a worker admit the same
//! `contextWindow`s, and the same ones are narrowed at run time.
//!
//! [ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md

use adam_agent_fs::{AgentManifest, Limits as FileLimits, Subagent};
use adam_llm_agent::{DEFAULT_MAX_PARALLEL, Limits, MAX_PARALLEL_LIMIT};
use adam_runtime::SessionBounds;

use crate::def::{GENERAL_SUBAGENT, SessionTarget, limits};

/// The number of tool calls of a model turn that run at once for an agent: the deployment's
/// (`MAX_PARALLEL_TOOL_CALLS`, or the loop's default) clamped to 1 to [`MAX_PARALLEL_LIMIT`],
/// **lowered** by the agent's own `limits.max_parallel`, which may never raise it.
///
/// The agent's build and the session bounds both use it, so a session can never be allowed more
/// than the agent runs at.
pub(crate) fn parallel_limit(deployment: Option<usize>, file: Option<usize>) -> usize {
    let allowed = deployment.map_or(DEFAULT_MAX_PARALLEL, |n| n.clamp(1, MAX_PARALLEL_LIMIT));
    match file {
        Some(asked) if asked > allowed => allowed,
        Some(asked) => asked.clamp(1, MAX_PARALLEL_LIMIT),
        None => allowed,
    }
}

/// The file of the root's local subagent that `target` names: the declared one, or, for a root
/// that declares none, the root's own file as the target `general` (a copy of the root, ADR 0115).
/// `None` for a remote target and for a name the manifest has not.
fn local_child<'a>(
    manifest: &'a AgentManifest,
    target: &SessionTarget,
) -> Option<&'a AgentManifest> {
    if target.remote {
        return None;
    }
    if manifest.subagents.is_empty() {
        return (target.name == GENERAL_SUBAGENT).then_some(manifest);
    }
    manifest.subagents.iter().find_map(|sub| match sub {
        Subagent::Local(child) if child.name == target.name => Some(child.as_ref()),
        _ => None,
    })
}

/// The folder's `limits:` block of the root's local subagent that `target` names.
fn folder_limits<'a>(
    manifest: &'a AgentManifest,
    target: &SessionTarget,
) -> Option<&'a FileLimits> {
    local_child(manifest, target)?.frontmatter.limits.as_ref()
}

/// The folder's `models:` list of the root's local subagent that `target` names: the aliases a
/// session of it may name, on top of the deployment's (ADR 0054 slice 11).
fn folder_models<'a>(manifest: &'a AgentManifest, target: &SessionTarget) -> &'a [String] {
    local_child(manifest, target)
        .and_then(|child| child.frontmatter.models.as_deref())
        .unwrap_or(&[])
}

/// Whether `target` names a local subagent of the root's manifest (a remote one, or a name the
/// manifest does not have, runs under the loop's defaults).
fn is_local(manifest: &AgentManifest, target: &SessionTarget) -> bool {
    local_child(manifest, target).is_some()
}

/// The bounds of one subagent a session may be started on (ADR 0054 decision 2): each option as
/// the subagent's folder or the deployment resolves it.
///
/// * `max_turns`, `max_tool_calls` and `max_output_tokens` are the folder's (`0` for the cap
///   when it names none, which leaves it to the model: ADR 0064), else the loop's defaults.
/// * `context_window` is `None`: see the module.
/// * `max_parallel_tool_calls` is [`parallel_limit`]: the deployment's lowered by the folder's.
///   What a *round asks for* above this bound is what `SessionBounds::admit` refuses, naming the
///   option (decision 2); a *folder* above the deployment's is clamped (decision 3).
/// * `time_limit` is the round's own limit (`limits.max_minutes`, or the remote's wait), and
///   `max_rounds` the root's effective `max_session_rounds`.
/// * `token_budget` is `None`: no folder caps a session's tokens today (ADR 0054 decision 4), so
///   `SessionBounds::admit` holds the request to the ADR's own 1,000 to 2^53 − 1.
/// * `tools` and `tools_complete` are what the caller passes: the names the subagent can be offered
///   (its own, and what every source of its node declares: `ToolSource::declared`; a declared name
///   may be a shape, `*__*` for a relayed `<server>__<tool>`) and whether they are every tool it can
///   have (a worker, which binds the agent; see `SessionBounds::tools_complete`), else an empty,
///   incomplete set (the control plane, which binds none). A remote target has the empty, incomplete
///   set whatever is passed: its tools are another system's, and the option is refused.
/// * `skills` is the names the subagent's folder selects ([`crate::def`]'s `session_targets`, from
///   the file's `skills:` alone): what a session's `skills` may name (ADR 0054, slice 7). A folder
///   always knows its skills, so the set is complete; a remote target has none and refuses the
///   option.
///
/// A remote subagent's rounds are runs of an agent of its own, and the ADR refuses every option
/// but `time_limit`, `max_rounds` and `instructions` on one: the loop's defaults stand for the
/// rest.
#[allow(clippy::too_many_arguments)] // the one function both callers share; each argument is one fact
pub(crate) fn bounds_of(
    manifest: &AgentManifest,
    target: &SessionTarget,
    deployment_parallel: Option<usize>,
    max_rounds: u32,
    models: Vec<String>,
    tools: Vec<String>,
    tools_complete: bool,
    skills: Vec<String>,
) -> SessionBounds {
    let (max_turns, max_tool_calls, max_output_tokens, parallel) = if is_local(manifest, target) {
        let file = folder_limits(manifest, target);
        let loop_limits: Limits = limits(file);
        (
            loop_limits.max_turns,
            loop_limits.max_tool_calls,
            file.and_then(|file| file.max_output_tokens).unwrap_or(0),
            parallel_limit(
                deployment_parallel,
                file.and_then(|file| file.max_parallel)
                    .map(|n| usize::try_from(n).unwrap_or(usize::MAX)),
            ),
        )
    } else {
        (
            Limits::default().max_turns,
            Limits::default().max_tool_calls,
            0,
            DEFAULT_MAX_PARALLEL,
        )
    };
    let mut models = models;
    models.extend(folder_models(manifest, target).iter().cloned());
    models.sort();
    models.dedup();
    SessionBounds {
        max_turns,
        max_tool_calls,
        max_output_tokens,
        context_window: None,
        // `parallel_limit` never gives more than the loop's own limit (32), so nothing is lost
        // here. If a hand-made value ever could not be carried, the bound is that limit, the
        // most the loop runs at once, and never "no bound", which would widen.
        max_parallel_tool_calls: u32::try_from(parallel).unwrap_or(MAX_PARALLEL_LIMIT as u32),
        // A round with no limit (`None`) is `0` here, which means the same: no limit.
        models,
        time_limit: target.within.map_or(0, |within| {
            u32::try_from(within.as_secs() / 60).unwrap_or(u32::MAX)
        }),
        max_rounds,
        // No folder caps a session's tokens today (ADR 0054, decision 4): any value narrows, and
        // `admit` holds a request to the ADR's own ceiling.
        token_budget: None,
        tools: if target.remote { Vec::new() } else { tools },
        tools_complete: tools_complete && !target.remote,
        skills: if target.remote { Vec::new() } else { skills },
    }
}

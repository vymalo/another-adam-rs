//! The `confine` scenarios (`@windows`): a command held in a Job Object is stopped, refused or left
//! alone by its limits.
//!
//! The steps run the real backend, `adam_confine::JobLimits`, over real commands (`cmd` and
//! PowerShell) through `adam_confine_testkit::run_command`. Nothing is faked.

#![allow(clippy::expect_used)] // a step asserts, so it panics on what it cannot find

use adam_confine::JobLimits;
use adam_confine_testkit::Ran;
use adam_workspace::{Confine, Enforcement, ProcessLimits, Stopped};
use cucumber::step::{Collection, Context};
use futures::future::LocalBoxFuture;
use regex::Regex;
use tokio::process::Command;

use crate::world::ScenarioWorld;

const MIB: u64 = 1 << 20;

/// What the scenario asked for and what happened.
#[derive(Debug, Default)]
pub struct Rig {
    limits: ProcessLimits,
    ran: Option<Ran>,
}

fn capture<'a>(ctx: &'a Context, name: &str) -> &'a str {
    ctx.matches
        .iter()
        .find(|(n, _)| n.as_deref() == Some(name))
        .map(|(_, v)| v.as_str())
        .unwrap_or_else(|| panic!("the step has no capture named {name:?}"))
}

fn number(ctx: &Context, name: &str) -> u64 {
    capture(ctx, name)
        .parse()
        .unwrap_or_else(|e| panic!("{name} is not a number: {e}"))
}

fn ran(world: &ScenarioWorld) -> &Ran {
    world
        .confine
        .ran
        .as_ref()
        .unwrap_or_else(|| panic!("a When step runs the command first"))
}

fn powershell(script: &str) -> Command {
    let mut cmd = Command::new("powershell.exe");
    cmd.args(["-NoProfile", "-NonInteractive", "-Command", script]);
    cmd
}

async fn run(world: &mut ScenarioWorld, cmd: Command) {
    let (ran, _) =
        adam_confine_testkit::run_command(&JobLimits::new(), &world.confine.limits, cmd).await;
    world.confine.ran = Some(ran);
}

fn memory_limit<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let limits = world.confine.limits;
        world.confine.limits = limits.with_memory(number(&ctx, "mib") * MIB);
    })
}

fn cpu_limit<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let limits = world.confine.limits;
        world.confine.limits = limits.with_cpu_seconds(number(&ctx, "seconds"));
    })
}

fn process_limit<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let limits = world.confine.limits;
        let n = u32::try_from(number(&ctx, "n")).expect("a small number of processes");
        world.confine.limits = limits.with_max_processes(n);
    })
}

fn commits<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let mib = number(&ctx, "mib");
        let script = format!(
            "$ErrorActionPreference = 'Stop'; \
             for ($i = 0; $i -lt {mib}; $i++) {{ \
               [void][System.Runtime.InteropServices.Marshal]::AllocHGlobal(1MB) }}; \
             'hog-finished'"
        );
        run(world, powershell(&script)).await;
    })
}

fn spins<'a>(world: &'a mut ScenarioWorld, _ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move { run(world, powershell("while ($true) { }")).await })
}

fn starts_a_second_program<'a>(
    world: &'a mut ScenarioWorld,
    _ctx: Context,
) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let mut cmd = Command::new("cmd.exe");
        cmd.args(["/c", "ping -n 2 127.0.0.1 >nul"]);
        run(world, cmd).await;
    })
}

fn stopped_for_memory<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let limit = number(&ctx, "mib") * MIB;
        assert_eq!(
            ran(world).stopped,
            Some(Stopped::Memory { limit }),
            "{:?}",
            ran(world)
        );
        assert!(
            !ran(world).stdout.contains("hog-finished"),
            "{:?}",
            ran(world)
        );
    })
}

fn stopped_for_cpu<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let seconds = number(&ctx, "seconds");
        assert_eq!(
            ran(world).stopped,
            Some(Stopped::Cpu { seconds }),
            "{:?}",
            ran(world)
        );
    })
}

fn failed<'a>(world: &'a mut ScenarioWorld, _ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move { assert_ne!(ran(world).ended.code, Some(0), "{:?}", ran(world)) })
}

fn says_not_enforced<'a>(_world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move {
        let what = capture(&ctx, "what").to_owned();
        let Enforcement::Partial(missing) = JobLimits::new().describe() else {
            panic!("the Job Object backend is partial");
        };
        assert!(missing.iter().any(|m| *m == what), "{missing:?}");
    })
}

/// The steps of the `confine` area.
pub fn register(collection: Collection<ScenarioWorld>) -> Collection<ScenarioWorld> {
    let re = |pattern: &str| {
        Regex::new(pattern).unwrap_or_else(|e| panic!("bad step pattern {pattern}: {e}"))
    };
    collection
        .given(
            None,
            re(r"^the command is held to (?<mib>\d+) MiB of memory$"),
            memory_limit,
        )
        .given(
            None,
            re(r"^the command is held to (?<seconds>\d+) s of CPU time$"),
            cpu_limit,
        )
        .given(
            None,
            re(r"^the command is held to (?<n>\d+) process(?:es)?$"),
            process_limit,
        )
        .when(None, re(r"^it commits (?<mib>\d+) MiB of memory$"), commits)
        .when(None, re(r"^it spins$"), spins)
        .when(
            None,
            re(r"^it starts a second program$"),
            starts_a_second_program,
        )
        .then(
            None,
            re(r"^it was stopped for its (?<mib>\d+) MiB memory limit$"),
            stopped_for_memory,
        )
        .then(
            None,
            re(r"^it was stopped for its (?<seconds>\d+) s CPU time limit$"),
            stopped_for_cpu,
        )
        .then(None, re(r"^it failed$"), failed)
        .then(
            None,
            re(r"^the backend says it does not enforce a (?<what>.+)$"),
            says_not_enforced,
        )
}

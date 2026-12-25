//! The coder's resume budget: how long a fresh process takes until `/healthz` answers 200, and until it claims a run that
//! waits (docs/architecture/05-runtime.md).
//!
//! 1. A task starts a run. As soon as a worker has claimed it, the coder gets SIGTERM.
//! 2. It must end with code 0 and leave the run `runnable` without a lease. When it does not, the clean park is broken, not
//!    the resume budget, and the scenario stops there.
//! 3. The container and its `/work` volume, the package cache, are removed: an empty cache is the worst case. The coder
//!    starts again, and both times are measured from the `StartedAt` of the container.
//!
//! The model answers this task's first call after six seconds (`[mock:resume]`,
//! dev/wiremock/mock-openai/mappings/resume-script.json), so the run is in flight when the signal comes.
//!
//! Variables: `CODER_URL` or `CODER_PORT` (8080), `CODER_TOKEN`, `COMPOSE_PROJECT_NAME` (as the stack was started),
//! `READY_CEILING_MS` and `CLAIM_CEILING_MS` (5000 each: on a machine with 24 cores both took under 400).

use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};

use super::super::a2a::{Agent, Events, message, now_ms, send_request};
use super::step;
use crate::afterwards::{Afterwards, Server, Step, up};
use crate::util::{Cmd, Report, TempDir, env_or, write_private};

const TASK: &str = "In http://git-server:8080/local/sandbox.git (base branch main), add hello.txt containing hello. [mock:resume]";

fn ceiling(name: &str) -> Result<u64> {
    let text = env_or(name, "5000");
    text.parse()
        .with_context(|| format!("{name} must be a number of milliseconds, not '{text}'"))
}

/// Asks again until there is an answer, or an error after `seconds`.
fn wait<T>(
    what: &str,
    seconds: u64,
    every_ms: u64,
    mut ask: impl FnMut() -> Result<Option<T>>,
) -> Result<T> {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(seconds) {
        if let Some(answer) = ask()? {
            return Ok(answer);
        }
        std::thread::sleep(Duration::from_millis(every_ms));
    }
    bail!("{what}: not within {seconds} s")
}

fn docker(args: &[&str]) -> Result<String> {
    let out = Cmd::new("docker").args(args).capture()?;
    if !out.success() {
        bail!("docker {}: {}", args.join(" "), out.stderr.trim());
    }
    Ok(out.stdout.trim().into())
}

fn sql(query: &str) -> Result<String> {
    let psql = ["psql", "-U", "postgres", "-d", "adam_test", "-tAc", query];
    docker(&[&["compose", "exec", "-T", "postgres"], &psql[..]].concat())
}

/// `<status> <whether a worker has it>` of a run.
fn state(run: &str) -> Result<String> {
    sql(&format!(
        "SELECT status || ' ' || (lease_owner IS NOT NULL) FROM adam_runs WHERE id='{run}'"
    ))
}

fn claimed(run: &str) -> Result<Option<()>> {
    Ok(state(run)?.ends_with(" true").then_some(()))
}

fn healthy(coder: &Agent) -> Result<Option<()>> {
    let url = format!("{}/healthz", coder.url);
    let args = [
        "-s",
        "-o",
        "/dev/null",
        "--fail",
        "--max-time",
        "5",
        "--noproxy",
        "127.0.0.1,localhost",
    ];
    Ok(Cmd::new("curl")
        .args(args)
        .arg(url)
        .capture()?
        .success()
        .then_some(()))
}

/// The run's id is the task's, a uuid. It goes into a query, so it is checked.
fn run_id(stream: &str) -> Option<String> {
    // The last line may be half written.
    let whole = &stream[..stream.rfind('\n')?];
    let events = Events::parse(whole).ok()?;
    let id = events.task_id().ok()?;
    let uuid = id.len() == 36 && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-');
    uuid.then(|| id.into())
}

pub fn run(report: &mut Report) -> Result<()> {
    let ready_ceiling = ceiling("READY_CEILING_MS")?;
    let claim_ceiling = ceiling("CLAIM_CEILING_MS")?;
    let coder = Agent::coder(30)?;
    wait(
        "the coder answers /healthz (start the stack first)",
        30,
        200,
        || healthy(&coder),
    )?;

    step("a run that a worker has claimed");
    let work = TempDir::new("resume")?;
    let (run, stream) = start_a_run(&coder, &work)?;
    wait("the run is claimed", 60, 200, || claimed(&run))?;
    report.ok(format!("run {run} is claimed"));

    step("SIGTERM parks it");
    // An open stream holds the server's shutdown for its grace time.
    drop(stream);
    let container = docker(&["compose", "ps", "-q", "coder"])?;
    docker(&["compose", "kill", "-s", "SIGTERM", "coder"])?;
    let exit = [
        "inspect",
        "-f",
        "{{.State.Status}} {{.State.ExitCode}}",
        &container,
    ];
    let ended = wait("the coder ends", 30, 200, || {
        Ok(Some(docker(&exit)?).filter(|s| s.starts_with("exited")))
    })?;
    let parked = state(&run)?;
    if ended != "exited 0" || parked != "runnable false" {
        bail!(
            "the clean park is broken: the container is '{ended}', want 'exited 0', and the run is '{parked}', want 'runnable false' (status, claimed)"
        );
    }
    report.ok("the coder ended with code 0 and left the run runnable, without a lease");

    step("a fresh coder on an empty cache");
    let mut after = Afterwards::new()?;
    after.then(&Step::Up("coder".into()))?;
    empty_the_cache(&container)?;
    docker(&[
        "compose",
        "--profile",
        "app",
        "up",
        "-d",
        "--no-build",
        "coder",
    ])?;
    let (ready, claim) = measure(&coder, &run)?;
    up("coder", &[])?;
    after.forget()?;
    for (what, ms, ceiling) in [
        ("ready", ready, ready_ceiling),
        ("first claim", claim, claim_ceiling),
    ] {
        report.check(
            ms <= ceiling,
            format!("{what} after {ms} ms (the ceiling is {ceiling})"),
            format!("{what} after {ms} ms, over the ceiling of {ceiling}"),
        );
    }
    Ok(())
}

/// Sends the task. Its run, and the client that reads the stream.
fn start_a_run(coder: &Agent, work: &TempDir) -> Result<(String, Server)> {
    let file = |name: &str| work.path().join(name);
    let (headers, body, stream) = (file("headers"), file("body"), file("stream"));
    write_private(&headers, coder.headers().as_bytes())?;
    std::fs::write(
        &body,
        send_request(&message("resume-e2e", TASK)).to_string(),
    )?;
    let at = |file: &std::path::Path| format!("@{}", file.display());
    let mut curl = Cmd::new("curl")
        .args([
            "-sSN",
            "--max-time",
            "90",
            "--noproxy",
            "127.0.0.1,localhost",
        ])
        .args([
            "-X",
            "POST",
            "-H",
            &at(&headers),
            "--data-binary",
            &at(&body),
        ])
        .arg(format!("{}/", coder.url))
        .command();
    let client = Server::start(&mut curl, &stream)?;
    let read = || std::fs::read_to_string(&stream).context("read the stream");
    let run = wait("the stream names the task", 10, 50, || Ok(run_id(&read()?)));
    let run = run.with_context(|| format!("the coder answered: {}", read().unwrap_or_default()))?;
    Ok((run, client))
}

/// Removes the container and the volume at its `/work`.
fn empty_the_cache(container: &str) -> Result<()> {
    let name = r#"{{range .Mounts}}{{if and (eq .Destination "/work") (eq .Type "volume")}}{{.Name}}{{end}}{{end}}"#;
    let volume = docker(&["inspect", "-f", name, container])?;
    if volume.is_empty() {
        bail!("the coder has no volume at /work");
    }
    docker(&["compose", "--profile", "app", "rm", "-f", "coder"])?;
    docker(&["volume", "rm", &volume]).map(drop)
}

/// The milliseconds from the start of the container to `/healthz` and to the claim. A worker may claim the run before the
/// server listens, so both are asked for in one loop.
fn measure(coder: &Agent, run: &str) -> Result<(u64, u64)> {
    let container = docker(&["compose", "ps", "-q", "coder"])?;
    let started = docker(&["inspect", "-f", "{{.State.StartedAt}}", &container])?;
    let (mut ready, mut claim) = (None, None);
    wait(
        "the fresh coder is ready and claims the run",
        60,
        50,
        || {
            if ready.is_none() {
                ready = healthy(coder)?.map(|()| now_ms());
            }
            if claim.is_none() {
                claim = claimed(run)?.map(|()| now_ms());
            }
            Ok(ready.zip(claim).map(drop))
        },
    )?;
    // Postgres reads the nanoseconds of docker's time.
    let started = sql(&format!(
        "SELECT floor(extract(epoch FROM timestamptz '{started}') * 1000)::bigint"
    ))?;
    let started: u64 = started.parse().context("the start of the container")?;
    let since = |at: Option<u64>| at.unwrap_or(0).saturating_sub(started);
    Ok((since(ready), since(claim)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_is_named_by_a_whole_line_and_a_uuid() {
        let id = "0198c0de-0000-7000-8000-000000000001";
        let line = |id: &str| format!("data: {{\"result\":{{\"task\":{{\"id\":\"{id}\"}}}}}}");
        assert_eq!(
            run_id(&format!("{}\n\ndata: {{\"res", line(id))).as_deref(),
            Some(id)
        );
        assert_eq!(run_id(&line(id)), None);
        assert_eq!(
            run_id(&format!(
                "{}\n",
                line("x' OR id<>'x' -- padding to 36 chars!")
            )),
            None
        );
    }

    #[test]
    fn waiting_ends() {
        assert!(wait::<()>("nothing", 0, 1, || Ok(None)).is_err());
        assert_eq!(wait("now", 1, 1, || Ok(Some(1))).unwrap(), 1);
    }
}

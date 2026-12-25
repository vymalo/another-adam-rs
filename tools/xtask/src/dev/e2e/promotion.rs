//! One promotion pass judged by a delegate over A2A (ADR 0096). Both programs are examples of `adam-memory-a2a`, built
//! here: the sample delegate (dev/promotion-delegate/main.rs), with a fixed rule and no model, and the pass
//! (dev/promotion-delegate/run_pass.rs), on the stores in memory of `adam-memory-testkit`. It needs no stack.
//!
//! 1. The delegate serves a card that declares `promotion/v1`.
//! 2. The pass has two candidates. The safe one is promoted with the remedy the delegate suggested. The one that teaches
//!    `rm -rf` is rejected with the delegate's reason, and no lesson is written for it.
//! 3. With a wrong token the pass fails and writes nothing.
//!
//! Variables: `DELEGATE_PORT` (8095), `DELEGATE_TOKEN` (dev-token), `CARGO_TARGET_DIR`, `TIMEOUT` (60, for the delegate to
//! answer).

use std::path::Path;
use std::time::Duration;

use anyhow::{Result, bail};

use super::super::a2a::{Agent, check_extensions, seconds, uri};
use super::step;
use crate::afterwards::Server;
use crate::util::{Captured, Cmd, Report, TempDir, env_or, root};

const RISKY: &str = "rm -rf";

pub fn run(report: &mut Report) -> Result<()> {
    let build = ["build", "-p", "adam-memory-a2a", "--examples", "--locked"];
    Cmd::new("cargo").args(build).run()?;
    let target = root().join(env_or("CARGO_TARGET_DIR", "target"));
    let example = |name: &str| target.join("debug/examples").join(name);

    step("the sample delegate serves");
    let work = TempDir::new("promotion")?;
    let log = work.path().join("delegate.log");
    let listen = format!("127.0.0.1:{}", env_or("DELEGATE_PORT", "8095"));
    let url = format!("http://{listen}");
    let token = env_or("DELEGATE_TOKEN", "dev-token");
    let mut delegate = Cmd::new(example("promotion-delegate"))
        .env("DELEGATE_LISTEN", &listen)
        .env("DELEGATE_TOKEN", &token)
        .command();
    let mut server = Server::start(&mut delegate, &log)?;
    let agent = Agent::new(&url, &token, 30)?;
    let card = wait_for_card(&agent, &mut server, &log, seconds("TIMEOUT", 60)?)?;
    check_extensions(report, &card, &[uri::PROMOTION]);

    step("one pass");
    let pass = |token: &str| {
        let pass = Cmd::new(example("promotion-pass"));
        pass.env("DELEGATE_URL", &url)
            .env("DELEGATE_TOKEN", token)
            .capture()
    };
    check_pass(report, &pass(&token)?);
    step("one pass with a wrong token");
    check_refused(report, &pass("not-the-token")?);
    Ok(())
}

/// The card, once the server that writes to `log` answers. A server that ended, or that is too late, is an error.
pub fn wait_for_card(
    agent: &Agent,
    server: &mut Server,
    log: &Path,
    seconds: u64,
) -> Result<serde_json::Value> {
    for _ in 0..seconds.max(1) * 5 {
        // First its life, then its answer: another server on the same port must not count.
        if !server.alive() {
            break;
        }
        let card = agent.card()?;
        if card.code == 200 && server.alive() {
            return Ok(card.json());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let log = std::fs::read_to_string(log).unwrap_or_default();
    bail!(
        "{} did not come up; its log ends:\n{}",
        agent.url,
        crate::afterwards::tail(&log, 1500)
    )
}

/// The lessons the pass left, one line each.
fn lessons(pass: &Captured) -> Vec<&str> {
    let lines = pass.stdout.lines();
    lines.filter(|l| l.starts_with("lesson ")).collect()
}

fn check_pass(report: &mut Report, pass: &Captured) {
    report.check(
        pass.success(),
        "the pass ran",
        format!("the pass failed: {}", pass.stderr.trim()),
    );
    let mut lines = pass.stdout.lines();
    for fact in [
        "candidates=2",
        "promoted=1",
        "rejected=1",
        "deferred=0",
        "watermark_advanced=true",
    ] {
        report.check(
            lines.clone().any(|l| l == fact),
            fact,
            format!("the pass does not say {fact}: {}", pass.stdout),
        );
    }
    report.check(
        lines.any(|l| l.starts_with("rejected_reason=the remedy holds `rm -rf`")),
        "the reason is the delegate's: the remedy holds `rm -rf`",
        format!("the reason is not the delegate's: {}", pass.stdout),
    );
    let lessons = lessons(pass);
    let good = |l: &&str| {
        l.contains("remedy=regenerate the lockfile. |")
            && l.contains("review=delegate:")
            && !l.contains(RISKY)
    };
    report.check(
        lessons.len() == 1 && lessons.iter().all(good),
        "the one lesson has the remedy the delegate suggested, and says who reviewed it",
        format!("the lessons are {lessons:?}, want one, reviewed, with the suggested remedy"),
    );
}

fn check_refused(report: &mut Report, pass: &Captured) {
    report.check(
        !pass.success() && lessons(pass).is_empty(),
        "it failed and wrote no lesson",
        format!(
            "a pass with a wrong token ended {:?} and wrote {:?}",
            pass.code,
            lessons(pass)
        ),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = "candidates=2\npromoted=1\nrejected=1\nrejected_reason=the remedy holds `rm -rf`, no\ndeferred=0\nwatermark_advanced=true\nlesson root_cause=x | remedy=regenerate the lockfile. | review=delegate:p1\n";

    fn failed(code: i32, stdout: &str, check: fn(&mut Report, &Captured)) -> bool {
        let mut report = Report::default();
        let pass = Captured {
            code: Some(code),
            stdout: stdout.into(),
            stderr: String::new(),
        };
        check(&mut report, &pass);
        report.failed()
    }

    #[test]
    fn each_fact_of_the_pass_is_checked() {
        assert!(!failed(0, GOOD, check_pass));
        assert!(failed(1, GOOD, check_pass));
        for line in GOOD.lines() {
            assert!(failed(0, &GOOD.replace(line, ""), check_pass), "{line}");
        }
        let risky = GOOD.replace("root_cause=x", "root_cause=rm -rf");
        assert!(failed(0, &risky, check_pass));
    }

    #[test]
    fn a_wrong_token_must_fail_and_write_nothing() {
        assert!(!failed(1, "", check_refused));
        assert!(failed(0, "", check_refused));
        assert!(failed(1, GOOD, check_refused));
    }
}

//! One A2A task becomes a branch on the git server and one pull request on mock-github. The coder's model is a script,
//! dev/wiremock/mock-openai/mappings/coder-script.json.
//!
//! `SCENARIO` picks what the person asks:
//!
//! * `default`: the coder lists the branches over MCP and writes hello.txt.
//! * `files`: it reads README.md first, with its own file tools.
//! * `scratch`: no repository is named. The coder builds `fib.sh` in a scratch project and asks where to put it. Nothing
//!   has left it until the person names an empty repository.
//! * `second-repo`: the task needs `local/library`, and the coder asks whether it may add it. `ANSWER` is `yes` or `no`.
//!   With a no, the git server is never asked for it and there is no pull request.
//! * `create-repo`: as `scratch`, but the coder offers to create the repository, private and empty, after the person's
//!   consent. `ANSWER` as above.
//!
//! A run that goes to its end is checked by `outcome` (the stream and its artifacts), `github` (the journals of the mocks
//! and the coder's credentials) and `remote` (what the git server holds).
//!
//! `GITHUB_AUTH` says how the stack was started: `token` (the default) or `app` (with `-f dev/compose.github-app.yaml`).
//! `EXPECT_INSTALLATION_LOOKUP=1`, for the first run after the coder started, also wants the lookup of the installation,
//! which the coder then keeps.
//!
//! Variables: `CODER_URL` or `CODER_PORT` (8080), `CODER_TOKEN`, `MOCK_GITHUB_URL` or `MOCK_GITHUB_PORT` (8082),
//! `MOCK_GITHUB_MCP_URL` or `MOCK_GITHUB_MCP_PORT` (8085), `MOCK_OPENAI_URL` or `MOCK_OPENAI_PORT` (8081), `GIT_SERVER_URL`
//! or `GIT_SERVER_PORT` (8083), `REPO_BASE_URL` (http://git-server:8080, for the coder), `MOCK_GITHUB_TOKEN`
//! (dev-github-token), `TIMEOUT` (300), `GIT_SERVER_LOGS` (a command that prints the git server's access log; the default
//! asks docker compose). It needs git.

mod asks;
mod github;
mod outcome;
mod remote;

use anyhow::Result;
use clap::ValueEnum;

use super::super::a2a::{Agent, address, message, now_ms, uri};
use super::step;
use crate::util::{Report, env_or};

#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
enum Variant {
    Default,
    Files,
    Scratch,
    SecondRepo,
    CreateRepo,
}

#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
enum Consent {
    Yes,
    No,
}

#[derive(Clone, Copy, Debug, PartialEq, ValueEnum)]
enum Auth {
    Token,
    App,
}

/// A choice in the environment.
fn choice<T: ValueEnum>(name: &str, default: &str) -> Result<T> {
    let text = env_or(name, default);
    T::from_str(&text, false).map_err(|_| {
        let all = T::value_variants().iter().filter_map(T::to_possible_value);
        let all: Vec<_> = all.map(|v| v.get_name().to_string()).collect();
        anyhow::anyhow!("{name} must be one of {}, not '{text}'", all.join(", "))
    })
}

/// One run of the scenario.
struct Run {
    variant: Variant,
    consent: Consent,
    coder: Agent,
    /// The project's name in a scratch scenario, and the slot of the workspace.
    slot: String,
    /// `<owner>/<name>` of the repository the work ends in.
    repo: String,
    /// Its address for the coder, inside the compose network.
    repo_url: String,
}

impl Run {
    fn from_env() -> Result<Self> {
        let variant = choice("SCENARIO", "default")?;
        let (owner, slot) = match variant {
            // A repository of this run's own, with a name the script knows (`fib-<hex>`): the git server makes it on first use for the owner `scratch`, and keeps it.
            Variant::Scratch | Variant::CreateRepo => ("scratch", format!("fib-{:x}", now_ms())),
            _ => ("local", "sandbox".into()),
        };
        let repo = format!("{owner}/{slot}");
        let base = env_or("REPO_BASE_URL", "http://git-server:8080");
        Ok(Self {
            variant,
            consent: choice("ANSWER", "yes")?,
            coder: Agent::coder(300)?.activating(&[uri::TEXT_STREAM]),
            repo_url: format!("{}/{repo}.git", base.trim_end_matches('/')),
            slot,
            repo,
        })
    }

    /// What the person asks. The marker picks the script, and the script takes the project's name from the text.
    fn task(&self) -> String {
        let (url, slot) = (&self.repo_url, &self.slot);
        let fib = "Write a fib.sh that prints the first 7 Fibonacci numbers.";
        match self.variant {
            Variant::Default => {
                format!("In {url} (base branch main), add hello.txt containing hello.")
            }
            Variant::Files => {
                format!("In {url} (base branch main), add hello.txt containing hello. [mock:files]")
            }
            Variant::SecondRepo => format!(
                "In {url} (base branch main), put our shared greeting into hello.txt. [mock:second-repo]"
            ),
            Variant::Scratch => {
                format!("{fib} I'll give you the repo later. [mock:scratch] {slot}")
            }
            Variant::CreateRepo => {
                format!("{fib} I'll give you a repo later. [mock:create-repo] {slot}")
            }
        }
    }
}

pub fn run(report: &mut Report) -> Result<()> {
    let run = Run::from_env()?;
    let auth = choice("GITHUB_AUTH", "token")?;
    let git = remote::GitServer(address("GIT_SERVER_URL", "GIT_SERVER_PORT", "8083"));
    let mocks = github::Mocks::of(run.variant)?;

    step(&format!("{:?}: {}", run.variant, run.task()));
    let before = mocks.before()?;
    let events = run.coder.say(report, &message("coder-e2e", &run.task()))?;
    let Some((last, all)) = asks::answer(report, &run, &mocks, &git, events)? else {
        return Ok(());
    };

    step("the stream and its artifacts");
    let pushed = outcome::check(report, &run, &last, &all);
    step("what the mocks saw");
    mocks.check_mcp(report, &run, auth, &before)?;
    mocks.check_pull_request(report, &run.repo, &pushed.branch)?;
    mocks.check_credentials(report, auth)?;
    step("what the git server holds");
    remote::check(report, &run, &git, &pushed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_choice_that_does_not_exist_is_refused() {
        assert_eq!(
            choice::<Variant>("XTASK_NO_SUCH_VARIABLE", "second-repo").unwrap(),
            Variant::SecondRepo
        );
        let e = choice::<Consent>("XTASK_NO_SUCH_VARIABLE", "maybe").unwrap_err();
        assert!(e.to_string().contains("one of yes, no, not 'maybe'"), "{e}");
    }
}

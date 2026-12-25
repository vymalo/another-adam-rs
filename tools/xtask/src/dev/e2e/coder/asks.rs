//! The turns in which the coder waits for the person, and what must not have happened before the answer.

use anyhow::Result;
use serde_json::json;

use super::super::super::a2a::{Events, INPUT_REQUIRED, add_part, check_state, message};
use super::super::super::journal;
use super::super::choices::answer_part;
use super::github::Mocks;
use super::remote::{GitServer, library_requests};
use super::{Consent, Run, Variant};
use crate::util::Report;

/// Answers what the coder asks. The events of the last turn, and of all of them. Nothing when a no ended the scenario.
pub fn answer(
    report: &mut Report,
    run: &Run,
    mocks: &Mocks,
    git: &GitServer,
    first: Events,
) -> Result<Option<(Events, Events)>> {
    let asked = Asked {
        run,
        mocks,
        git,
        task: match run.variant {
            Variant::Default | Variant::Files => return Ok(Some((first.clone(), first))),
            _ => first.task_id()?.to_string(),
        },
    };
    match run.variant {
        Variant::SecondRepo => asked.second_repo(report, first),
        Variant::CreateRepo => asked.create_repo(report, first),
        _ => asked.scratch(report, first).map(Some),
    }
}

struct Asked<'a> {
    run: &'a Run,
    mocks: &'a Mocks,
    git: &'a GitServer,
    task: String,
}

/// The task waits, with these words in its stream.
fn check_waits(report: &mut Report, events: &Events, wants: &[&str]) {
    check_state(report, events, INPUT_REQUIRED);
    let lines = events.lines();
    for want in wants {
        report.check(
            lines.iter().any(|l| l.contains(want)),
            format!("the coder says \"{want}\""),
            format!("the coder does not say \"{want}\""),
        );
    }
}

impl Asked<'_> {
    fn reply(&self, report: &mut Report, text: &str) -> Result<Events> {
        let mut message = message("coder-e2e", text);
        message["taskId"] = json!(self.task);
        self.run.coder.say(report, &message)
    }

    /// The person picks the answer in the set the tool's call asked. Words never grant, and a typed `no` is never a no
    /// (crates/adam-coder/src/tools/consent.rs).
    fn consent(&self, report: &mut Report, ask_id: &str) -> Result<Events> {
        let value = match self.run.consent {
            Consent::Yes => "yes",
            Consent::No => "no",
        };
        let mut message = message("coder-e2e", "(the answer)");
        message["taskId"] = json!(self.task);
        add_part(
            &mut message,
            answer_part(&json!(ask_id), &[("consent", value)]),
        );
        self.run.coder.say(report, &message)
    }

    fn check_no_pull(&self, report: &mut Report) -> Result<()> {
        let pulls = self.mocks.github.pulls()?.len();
        report.check(
            pulls == 0,
            "no pull request was opened",
            format!("{pulls} pull request(s) were opened"),
        );
        Ok(())
    }

    /// The git server makes a repository when it is first asked for, so its listing tells whether it was.
    fn check_unknown(&self, report: &mut Report) -> Result<()> {
        let repo = &self.run.repo;
        report.check(
            !self.git.lists(repo)?,
            format!("the git server has not been asked for {repo}"),
            format!("the git server knows {repo} already"),
        );
        Ok(())
    }

    fn scratch(&self, report: &mut Report, first: Events) -> Result<(Events, Events)> {
        check_waits(report, &first, &["which repository should I publish it to"]);
        self.check_no_pull(report)?;
        self.check_unknown(report)?;
        // The person names the repository in their own words: that is what lets the coder publish there.
        let last = self.reply(report, &format!("Publish it to {}", self.run.repo_url))?;
        let all = first.and(&last);
        Ok((last, all))
    }

    fn create_repo(&self, report: &mut Report, first: Events) -> Result<Option<(Events, Events)>> {
        let repo = &self.run.repo;
        check_waits(report, &first, &[]);
        let second = self.reply(report, &format!("Create {repo} and put it there"))?;
        let create = format!("Create {repo}");
        let question = format!("May I create the repository {repo} on ");
        let private = "It will be private and empty";
        check_waits(report, &second, &[&question, private, &create]);
        self.check_created(report, 0)?;
        self.check_unknown(report)?;

        let last = self.consent(report, "ask-cr-call-5")?;
        if self.run.consent == Consent::No {
            check_waits(report, &last, &["I did not create the repository"]);
            self.check_created(report, 0)?;
            self.check_unknown(report)?;
            self.check_no_pull(report)?;
            return Ok(None);
        }
        self.check_created(report, 1)?;
        let all = first.and(&second).and(&last);
        Ok(Some((last, all)))
    }

    /// mock-github was asked to create the repository this often, for this name, private and empty.
    fn check_created(&self, report: &mut Report, times: usize) -> Result<()> {
        let pattern = json!({"method": "POST", "urlPath": "/orgs/scratch/repos"});
        let made = self.mocks.github.find(pattern)?;
        let asked: Vec<_> = made.iter().map(journal::body).collect();
        let slot = &self.run.slot;
        let good = asked
            .iter()
            .all(|b| b["name"] == **slot && b["private"] == true && b["auto_init"] == false);
        report.check(
            asked.len() == times && good,
            format!("mock-github saw {times} creation(s) of {slot}, private and empty"),
            format!(
                "mock-github saw {asked:?}, want {times} creation(s) of {slot}, private and empty"
            ),
        );
        Ok(())
    }

    fn second_repo(&self, report: &mut Report, first: Events) -> Result<Option<(Events, Events)>> {
        let asks = [
            "May I add the repository local/library",
            r#"The agent says why: "the shared greeting lives in greeting.txt there""#,
            "Yes, add local/library",
        ];
        check_waits(report, &first, &asks);
        self.check_no_pull(report)?;
        self.check_library(report, false)?;

        let last = self.consent(report, "ask-sr-call-2")?;
        if self.run.consent == Consent::No {
            check_waits(report, &last, &["I could not add the library repository"]);
            self.check_library(report, false)?;
            self.check_no_pull(report)?;
            return Ok(None);
        }
        self.check_library(report, true)?;
        let all = first.and(&last);
        Ok(Some((last, all)))
    }

    /// Whether this run asked the git server for the library. The repository is seeded, so only the access log tells.
    fn check_library(&self, report: &mut Report, want: bool) -> Result<()> {
        let n = library_requests()?.saturating_sub(self.mocks.library_before);
        report.check(
            (n > 0) == want,
            format!("the git server was asked for local/library {n} time(s)"),
            format!("the git server was asked for local/library {n} time(s), which is wrong here"),
        );
        Ok(())
    }
}

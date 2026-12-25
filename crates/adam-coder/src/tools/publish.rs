//! `commit_and_push { message, pull_request?, repo? }` and
//! `open_pull_request { title, body, accept_red_checks?, repo? }`.

use adam::Artifact;
use adam::prelude::*;
use adam_llm_agent::TRUNCATION_MARKER_PREFIX;
use adam_workspace::{NewPullRequest, Slot, WorkspaceError};
use serde_json::json;

use super::checks::ChecksReport;
use super::gitcli::{GitAt, commits_ahead, head_sha, head_tree};
use super::named::key_of_argument;
use super::notes::{PullRef, PullRequestNote, PushedBranch};
use super::{Outcome, ToolEnv, cancelled, non_empty, notes_error, scratch, workspace_error};

/// The name of [`commit_and_push`], which the agent also needs to tell its results apart in the
/// conversation (see [`pushed_in`]).
pub(crate) const COMMIT_AND_PUSH: &str = "commit_and_push";

/// The name of the artifact [`open_pull_request`] (and the `pull_request` of [`commit_and_push`])
/// emits: `url`, `number` (a string), `branch`, `repository`, `commit` (the pull request's head)
/// and `verified` (the checks passed on exactly that code). It is also the exporter's outcome
/// contract (`adam_export::PULL_REQUEST_ARTIFACT`, ADR 0087 slice E4), which reads `number`,
/// `repository` and `verified`.
pub const PULL_REQUEST_ARTIFACT: &str = "pull_request";

/// The repository and branch that the text of a `commit_and_push` result ends with: the last two
/// lines, `repository: <url>` then `branch: <name>`, which name the line of work a later task may
/// continue (the run's own branch, or the branch it continued).
///
/// This is the **fallback** for learning which branches exist: the tool records them itself in the
/// run's notes (`RunNotes::pushed_branches`), and a run that continues another reads the notes of
/// that run. The text is read only when those are not there (another worker's volume), and with
/// the care a text calls for: only the final two lines count (a line like them anywhere else is
/// whatever the tool or a repository wrote), and a result that history truncation cut
/// ([`TRUNCATION_MARKER_PREFIX`]) is not read at all, because the cut is exactly where the lines
/// were.
pub(crate) fn pushed_in(text: &str) -> Option<(String, String)> {
    if text.contains(TRUNCATION_MARKER_PREFIX) {
        return None;
    }
    let mut last = text.lines().rev();
    let branch = last.next()?.strip_prefix("branch: ")?.trim();
    let repository = last.next()?.strip_prefix("repository: ")?.trim();
    (!repository.is_empty() && !branch.is_empty())
        .then(|| (repository.to_owned(), branch.to_owned()))
}

// Commits everything in the worktree and pushes the run's branch. In a scratch project it commits
// locally and does nothing else (`scratch::commit_locally`).
//
// Idempotent by construction: with no changes `commit_all` does nothing, the
// reported commit is `HEAD`, and pushing a commit the remote already has is a
// no-op. So running it twice (a crash before the result was journaled) neither
// duplicates a commit nor a push.
//
// It also gives the pushed commit its verdict: a `checks` artifact bound to the pushed
// SHA (see `checks_for_pushed`), emitted before `branch`. The verdict is a pure function
// of the run's notes, the SHA and its tree, so the second run of a step emits the same
// artifact, with the same content-derived id.

/// The pull request a [`commit_and_push`] opens (or updates) in the same call, after the commit and
/// the push: the arguments of [`open_pull_request`], whose gate and path it runs.
#[derive(serde::Deserialize, adam::__private::schemars::JsonSchema)]
#[schemars(crate = "adam::__private::schemars")]
pub struct PullRequestArgs {
    /// Conventional Commit style title
    pub title: String,
    /// Markdown: summary, then verification
    pub body: String,
    /// Set true ONLY when the user explicitly said, in this conversation, that a pull request with failing (or no) checks is acceptable. Never set it on your own judgement.
    pub accept_red_checks: Option<bool>,
}

/// Commit every change in the worktree with the given message and push the
/// branch. Use a Conventional Commit message (feat(scope): ..., fix: ...).
/// Make small, focused commits: call it after each coherent piece of work. When the work is done,
/// pass `pull_request` to open (or update) the pull request in this same call, after the same check
/// `open_pull_request` requires; leave it out to commit only, or to open the pull request later with
/// `open_pull_request`. With several repositories in the workspace, say which with `repo`. In a
/// scratch project it only commits, locally: nothing is pushed.
#[tool(label = "Commit and push", icon = "git", parallel = "exclusive")]
pub async fn commit_and_push(
    env: State<ToolEnv>,
    ctx: &ToolCtx,
    /// Commit message
    message: String,
    /// The pull request to open (or update) after the push, in this same call. Leave it out to commit only.
    pull_request: Option<PullRequestArgs>,
    /// The slot to commit and push: its name, or the repository's address. Leave out when the workspace has one.
    repo: Option<String>,
) -> Outcome {
    if ctx.is_cancelled() {
        return Err(cancelled("nothing was committed or pushed"));
    }
    let Some(message) = non_empty(&message) else {
        return Ok(ToolOutput::error("message is required"));
    };
    let slot = match env.slot_to_write(ctx, repo.as_deref()).await {
        Ok(slot) => slot,
        Err(outcome) => return outcome,
    };
    let run = ctx.root_run_id().to_string();
    let mut notes = env.notes.load(&run).await.map_err(|e| notes_error(&e))?;
    if notes.cycles_exhausted(
        slot.worktree().is_none(),
        env.settings.cycle_limit(slot.worktree().is_none()),
    ) {
        return Ok(ToolOutput::error(
            "Check-cycle limit reached with failing checks: nothing may be committed or \
             pushed. Stop now and report what you did and which check still fails.",
        ));
    }
    // A scratch project has no remote: the commit is local, and nothing else happens (no push,
    // no `branch`, no verdict bound to a pushed commit). A `pull_request` in the same call is
    // refused as `open_pull_request` refuses one there.
    let Some(wt) = slot.worktree().cloned() else {
        let committed = match slot.scratch() {
            Some(scratch) => {
                scratch::commit_locally(&slot, scratch, message, &env.settings.identity).await
            }
            None => Ok(ToolOutput::error(format!(
                "`{}` is not a repository: nothing can be committed there",
                slot.dir()
            ))),
        };
        return with_pull_request(&env, ctx, slot, committed, pull_request).await;
    };

    // What the person may write, asked of GitHub as the person, before anything is committed or pushed.
    env.allow(ctx, &wt.repo().url, adam_person::Need::Write)
        .await?;

    let committed = match wt.commit_all(message, &env.settings.identity).await {
        Ok(sha) => sha,
        Err(e @ adam_workspace::WorkspaceError::Invalid(_)) => {
            return Ok(ToolOutput::error(e.to_string()));
        }
        Err(e) => return Err(workspace_error(&e)),
    };
    let base = &wt.repo().base_branch;
    let ahead = commits_ahead(&GitAt::worktree(&wt), base).await;
    if committed.is_none() && ahead == Some(0) {
        return Ok(ToolOutput::error(format!(
            "Nothing to commit: the worktree has no changes and the branch has no commits \
             beyond origin/{base}. Make the change first."
        )));
    }
    let Some(sha) = head_sha(&GitAt::worktree(&wt)).await else {
        return Err(ToolError::Transient(
            "cannot read HEAD of the worktree".into(),
        ));
    };

    super::changed::note_start(&mut notes, &wt).await;

    ctx.emit_progress(format!(
        "pushing {} ({})",
        wt.branch(),
        &sha[..sha.len().min(10)]
    ))
    .await;
    let pushed = if env.settings.signed_commits {
        wt.push_signed(&*env.code_host).await
    } else {
        wt.push().await
    };
    if let Err(e) = pushed {
        return Err(env.delivery_error(ctx, &e).await);
    }

    // A signed push replaces the commits with the host's, on the same trees: the sha is the host's.
    let sha = if env.settings.signed_commits {
        head_sha(&GitAt::worktree(&wt)).await.unwrap_or(sha)
    } else {
        sha
    };
    notes.pushed_sha = Some(sha.clone());
    // The line of work this push belongs to, recorded by the tool itself: what a later task of the
    // conversation may continue. Its own branch, or the branch the run continues.
    if let Some(repo) = key_of_argument(&wt.repo().url) {
        notes.name_pushed_branches([PushedBranch {
            repo,
            branch: wt.branch().to_owned(),
            base: Some(wt.repo().base_branch.clone()),
            shas: vec![sha.clone()],
        }]);
    }
    env.notes
        .save(&run, &notes)
        .await
        .map_err(|e| notes_error(&e))?;

    // The verdict on exactly what was pushed, before the branch that names it.
    let pushed_tree = head_tree(&GitAt::worktree(&wt)).await;
    let checks = checks_for_pushed(&notes, &sha, pushed_tree.as_deref())
        .in_repository(&wt.repo().url)
        .into_artifact(&env.redactor);

    let own = wt.local_branch();
    let mut summary = match &committed {
        Some(_) => format!("Committed {sha} and pushed branch {own}."),
        None => format!("Nothing new to commit; branch {own} is pushed at {sha}."),
    };
    if let Some(line) = wt.continues() {
        summary.push_str(&format!(
            "\nThis run continues {line}, which has not been changed: the pull request (in this \
             call, or open_pull_request) moves it to this commit once the checks have passed on \
             exactly this code."
        ));
    }
    // What a later task of this conversation may continue: the line of work, not necessarily the
    // branch that was just pushed. It is the last two lines of the result (see `pushed_in`), after
    // the pull request's text when the same call opened one.
    let trailer = format!("\nrepository: {}\nbranch: {}", wt.repo().url, wt.branch());
    let mut out = ToolOutput::text(summary)
        .with_artifact(checks)
        .with_artifact(Artifact::new(
            "branch",
            Some("application/json".into()),
            branch_data(wt.repo().url.as_str(), &wt, base, &sha),
        ));
    out.artifacts
        .extend(super::changed::files_changed(&env, ctx, &notes).await);
    let mut out = with_pull_request(&env, ctx, slot, Ok(out), pull_request).await?;
    if !out.is_error {
        out.content.push_str(&trailer);
    }
    Ok(out)
}

/// What a [`commit_and_push`] that carried a `pull_request` does after the commit and the push:
/// the pull request's own result, appended to the commit's, through the gate and the path of
/// [`open_pull_request`] (the commit already resolved the slot, so the gate is not repeated here).
///
/// A refusal is the commit's result marked as an error, with the pull request's words after the
/// commit's: the commit and the push stand, as they do when the second call of the two-call flow is
/// refused. A commit that was itself refused opens nothing.
async fn with_pull_request(
    env: &ToolEnv,
    ctx: &ToolCtx,
    slot: Slot,
    commit: Outcome,
    pull_request: Option<PullRequestArgs>,
) -> Outcome {
    let Some(pull_request) = pull_request else {
        return commit;
    };
    let mut out = commit?;
    if out.is_error {
        return Ok(out);
    }
    if ctx.is_cancelled() {
        return Err(cancelled("no pull request was opened"));
    }
    let opened = match (
        non_empty(&pull_request.title),
        non_empty(&pull_request.body),
    ) {
        (Some(title), Some(body)) => {
            open_in(
                env,
                ctx,
                slot,
                title,
                body,
                pull_request.accept_red_checks.unwrap_or(false),
            )
            .await?
        }
        _ => ToolOutput::error("title and body are required"),
    };
    out.content.push('\n');
    out.content.push_str(&opened.content);
    out.artifacts.extend(opened.artifacts);
    out.is_error = opened.is_error;
    Ok(out)
}

/// The data of the `branch` artifact: the branch the commit was pushed to (the run's own), and,
/// when the run continues another branch that the commit has not been published to yet, which
/// one (`continues`).
fn branch_data(
    repository: &str,
    wt: &adam_workspace::Worktree,
    base: &str,
    commit: &str,
) -> serde_json::Value {
    let mut data = json!({
        "repository": repository,
        "branch": wt.local_branch(),
        "base_branch": base,
        "commit": commit,
    });
    if let Some(line) = wt.continues() {
        data["continues"] = json!(line);
    }
    data
}

/// The `checks` verdict on the pushed commit `sha`, whose tree is `tree`.
///
/// If a `run_checks` of the run ran on that very tree (the worktree as `git add -A` would
/// commit it, which is what `commit_all` stages), the most recent such run, in any slot of the
/// workspace, decides ([`RunNotes::checked`](super::notes::RunNotes::checked)): its report is bound
/// to `sha`. A tree id is a content address, so it is the same code whichever slot checked it, and
/// the most recent check of that code wins. Otherwise the commit was not checked: `passed: false`
/// and a finding saying which trees differ (the last run's, whatever its slot). So a green
/// report for a commit always means the code in that commit was checked.
fn checks_for_pushed(
    notes: &super::notes::RunNotes,
    sha: &str,
    tree: Option<&str>,
) -> ChecksReport {
    let last = notes.checks.last.as_ref();
    match (tree.and_then(|tree| notes.checked(tree)), tree) {
        (Some(record), Some(tree)) => match &record.report {
            Some(report) => report.bound_to(sha, tree, record.passed),
            // Notes written before reports were kept: the verdict without the findings.
            None => ChecksReport {
                passed: record.passed,
                commit: sha.to_owned(),
                tree: Some(tree.to_owned()),
                repository: None,
                environment: None,
                preexisting: record.preexisting,
                base_commit: record.base_commit.clone(),
                reused: false,
                summary: Some(format!(
                    "`{}` {}; checked on the identical tree before it was committed",
                    record.command,
                    if record.passed { "passed" } else { "failed" }
                )),
                findings: Vec::new(),
            },
        },
        _ => ChecksReport::unchecked(
            sha,
            tree,
            last.and_then(|l| l.tree.as_deref()),
            last.is_some(),
        ),
    }
}

// Opens the pull request for the pushed branch. A `commit_and_push` that carries a `pull_request`
// runs this same gate and path in the same call, after its commit and push (`open_in`).
//
// Refuses unless the branch's `HEAD` was pushed by `commit_and_push` and the
// most recent check run on **exactly the code the pull request contains** (the
// tree of `HEAD`, whichever slot ran it) passed; a change made after the run, committed or not, is
// unverified. The one override is `accept_red_checks: true`, which
// the prompt reserves for explicit user consent; it never overrides an
// exhausted check budget, and a pull request opened that way says so in its
// body (on a pull request that was already open, in a comment). When the run continues a branch,
// its commits are on the run's own branch until this point: only after the gate has passed is the
// continued branch fast-forwarded to the pushed commit (`Worktree::publish`, never forced), so a
// pull request that is open for it never carries code the gate did not see. Idempotent: a pull
// request that is already open for the branch (the run continued a branch an earlier task opened
// it for, or this call is repeated) is reported as it is, and `CodeHost::open_pull_request` would
// return it instead of creating another in any case.

/// Open the pull request for the pushed branch. Requires that everything is
/// pushed with commit_and_push and that the last check run passed on exactly
/// this code (re-run the checks after your last change). The body must have a
/// summary and a verification section listing the commands you ran and their
/// results. If you continue a branch that already has an open pull request, this
/// updates it with your commits (after the same check) instead of opening another. With several
/// repositories in the workspace, say which one with `repo`.
#[tool(label = "Open a pull request", icon = "git", parallel = "exclusive")]
pub async fn open_pull_request(
    env: State<ToolEnv>,
    ctx: &ToolCtx,
    /// Conventional Commit style title
    title: String,
    /// Markdown: summary, then verification
    body: String,
    /// Set true ONLY when the user explicitly said, in this conversation, that a pull request with failing (or no) checks is acceptable. Never set it on your own judgement.
    accept_red_checks: Option<bool>,
    /// The slot to open the pull request for: its name, or the repository's address. Leave out when the workspace has one.
    repo: Option<String>,
) -> Outcome {
    if ctx.is_cancelled() {
        return Err(cancelled("no pull request was opened"));
    }
    let (Some(title), Some(body)) = (non_empty(&title), non_empty(&body)) else {
        return Ok(ToolOutput::error("title and body are required"));
    };
    let accept_red = accept_red_checks.unwrap_or(false);
    let slot = match env.slot_to_write(ctx, repo.as_deref()).await {
        Ok(slot) => slot,
        Err(outcome) => return outcome,
    };
    open_in(&env, ctx, slot, title, body, accept_red).await
}

/// The gate, the fast-forward and the pull request itself, once the slot is resolved: what
/// [`open_pull_request`] runs, and what the `pull_request` of [`commit_and_push`] runs after its
/// commit and push, so there is one gate and one path. `title` and `body` are not empty.
async fn open_in(
    env: &ToolEnv,
    ctx: &ToolCtx,
    slot: Slot,
    title: &str,
    body: &str,
    accept_red: bool,
) -> Outcome {
    let Some(wt) = slot.worktree().cloned() else {
        return Ok(ToolOutput::error(format!(
            "`{}` is a scratch project: it has no remote, so nothing is pushed from it and there \
             is no pull request to open from it. Once the person names a repository, publish the \
             project there with publish_scratch, then commit_and_push and open_pull_request with \
             `repo` set to the slot it makes.",
            slot.dir()
        )));
    };
    let run = ctx.root_run_id().to_string();
    let mut notes = env.notes.load(&run).await.map_err(|e| notes_error(&e))?;
    let max = env.settings.max_check_cycles;

    if notes.cycles_exhausted(false, max) {
        return Ok(ToolOutput::error(format!(
            "Check-cycle limit reached ({} of {max}) with failing checks: no pull request may \
             be opened. Stop now and report what you did and which check still fails.",
            notes.failures_in(false)
        )));
    }
    let Some(head) = head_sha(&GitAt::worktree(&wt)).await else {
        return Err(ToolError::Transient(
            "cannot read HEAD of the worktree".into(),
        ));
    };
    if notes.pushed_sha.as_deref() != Some(head.as_str()) {
        return Ok(ToolOutput::error(format!(
            "The branch is not pushed at its current commit ({head}). Call commit_and_push \
             first (uncommitted changes are not in the pull request)."
        )));
    }

    // "Green" means: the most recent check run on exactly the code this pull request contains (the
    // tree of the pushed HEAD, in whichever slot it ran) passed. A change made after the checks
    // passed, committed or not, is not verified.
    let tree = head_tree(&GitAt::worktree(&wt)).await;
    let verified = notes.verified_tree(tree.as_deref());
    // A check that fails on the base commit too is the repository's: it does not stop the pull
    // request, which says so (ADR 0026).
    let preexisting = tree
        .as_deref()
        .and_then(|tree| notes.preexisting_on(tree))
        .cloned();
    let red = !verified && preexisting.is_none();
    if red && !accept_red {
        let on_this_code = tree.as_deref().and_then(|tree| notes.checked(tree));
        let why = match (on_this_code, &notes.checks.last) {
            (Some(record), _) => format!(
                "the last check run (`{}`) failed with {}",
                record.command,
                super::notes::exit_phrase(record.exit_code)
            ),
            (None, None) => "no check was run".to_owned(),
            (None, Some(last)) if !last.passed => format!(
                "the last check run (`{}`) failed with {}",
                last.command,
                super::notes::exit_phrase(last.exit_code)
            ),
            (None, Some(last)) => format!(
                "the code changed since the last passing check run (`{}`): the branch is not \
                 the code that was verified",
                last.command
            ),
        };
        return Ok(ToolOutput::error(format!(
            "Refusing to open a pull request: {why}. Fix the problem, then re-run the checks \
             after your last change and push again. Only if the user has explicitly accepted a \
             pull request without verified checks (ask with the `questions` tool if unsure), call again \
             with accept_red_checks: true."
        )));
    }

    // A run that continues a branch has pushed its commits to its own branch only. Until this
    // point nothing has touched the branch (or the pull request) it continues: the gate above is
    // what lets the work in. Now the continued branch is moved to the pushed commit, never
    // forced, so a pull request that is open for it carries exactly the code that was verified.
    if let Some(line) = wt.continues() {
        ctx.emit_progress(format!("updating {line} with {}", wt.local_branch()))
            .await;
        if let Err(e) = wt.publish().await {
            return match e {
                WorkspaceError::Conflict(_) => Ok(ToolOutput::error(format!(
                    "Refusing to update {line}: the branch moved on the remote since this task \
                     started (someone pushed to it), and adding this run's commits would overwrite \
                     that. Nothing was changed on {line}; this run's commits are safe on {}. Do not \
                     retry and do not push anywhere else: tell the person what happened and ask how \
                     to go on with the `questions` tool.",
                    wt.local_branch()
                ))),
                e => Err(env.delivery_error(ctx, &e).await),
            };
        }
        // From here on the branch carries the commits: whatever goes wrong next, the verdict must
        // not say that it was not updated.
        notes.published = true;
        env.notes
            .save(&run, &notes)
            .await
            .map_err(|e| notes_error(&e))?;
    }

    let mut body = body.to_owned();
    if red {
        body.push_str(RED_NOTE_IN_BODY);
    }
    if let (false, Some(record)) = (verified, &preexisting) {
        body.push_str(&preexisting_note(record, &wt.repo().base_branch));
    }
    // A pull request that already exists for the branch (the run continues a branch an earlier
    // task opened it for) is what this call reports: the branch now carries this run's commits,
    // and nothing else is to be opened. For a continued branch the pull request is the one of that
    // branch whatever base it was opened against (a run that disagrees about the base must not
    // get a second pull request); otherwise it is the one from this head against this base.
    let found = if wt.continues().is_some() {
        env.code_host
            .find_pull_request_on_head(wt.repo(), wt.branch())
            .await
    } else {
        env.code_host
            .find_pull_request(wt.repo(), wt.branch())
            .await
    };
    let existing = match found {
        Ok(found) => found,
        Err(e) => return Err(env.delivery_error(ctx, &e).await),
    };
    let reused = existing.is_some();
    let pr = match existing {
        Some(pr) => pr,
        None => {
            ctx.emit_progress(format!("opening a pull request from {}", wt.branch()))
                .await;
            let opened = env
                .code_host
                .open_pull_request(NewPullRequest {
                    repo: wt.repo().clone(),
                    head: wt.branch().to_owned(),
                    title: title.to_owned(),
                    body,
                    draft: env.settings.draft_pull_requests,
                })
                .await;
            match opened {
                Ok(pr) => pr,
                Err(e) => return Err(env.delivery_error(ctx, &e).await),
            }
        }
    };
    // The pull request is recorded before anything else is done for it: it is delivered.
    let already_noted = notes.pull_request.as_ref().is_some_and(|p| {
        p.number == pr.number
            && p.red_checks_accepted
            && p.commented_sha.as_deref() == Some(head.as_str())
    });
    notes.pull_request = Some(PullRequestNote {
        url: pr.url.clone(),
        number: pr.number,
        red_checks_accepted: red,
        commented_sha: already_noted.then(|| head.clone()),
    });
    // The code that passed the run's own checks when the gate let it in: what stands in for a CI
    // on a pull request nothing else ever checked (`merge_pull_request`).
    if verified {
        notes.verify_sha(&head);
    }
    // A pull request opened with red checks accepted is not one to merge on that acceptance
    // (`merge_pull_request` asks the person again).
    if red && let Some(repo) = key_of_argument(&wt.repo().url) {
        notes.name_red_pulls([PullRef {
            repo,
            number: pr.number,
        }]);
    }
    env.notes
        .save(&run, &notes)
        .await
        .map_err(|e| notes_error(&e))?;
    // The body of a pull request that was already open is not ours to rewrite, so the note that
    // the update was not verified goes into a comment, once per pushed commit (a call that
    // repeats finds it in the notes). A comment that cannot be posted does not undo the update
    // (the branch has the commits and the pull request is reported): the model is told, so that
    // it says so to the person.
    let mut comment_failed = None;
    if reused && red && !already_noted {
        match env
            .code_host
            .comment_on_pull_request(wt.repo(), pr.number, RED_NOTE_IN_COMMENT)
            .await
        {
            Ok(()) => {
                if let Some(note) = notes.pull_request.as_mut() {
                    note.commented_sha = Some(head.clone());
                }
                env.notes
                    .save(&run, &notes)
                    .await
                    .map_err(|e| notes_error(&e))?;
            }
            Err(e) => {
                tracing::warn!(error = %e, "cannot comment on the pull request");
                comment_failed = Some(e.to_string());
            }
        }
    }

    let mut text = if reused {
        let mut text = format!(
            "Pull request #{} for {} was already open, and it now carries this run's commits: \
             {}\nIts title and description are unchanged.",
            pr.number,
            wt.branch(),
            pr.url
        );
        if red {
            match &comment_failed {
                None => text.push_str(" A comment says the update was not verified."),
                Some(why) => text.push_str(&format!(
                    " The comment that says the update was not verified could not be posted \
                     ({why}): tell the person."
                )),
            }
        }
        text
    } else {
        format!("Pull request #{} is open: {}", pr.number, pr.url)
    };
    if let (false, Some(record)) = (verified, &preexisting) {
        text.push_str(&format!(
            "\nThe last check run (`{}`) fails on origin/{} too, so it did not stop the pull \
             request; it says so in its body.",
            record.command,
            wt.repo().base_branch
        ));
    }
    if let Ok(dirty) = wt.status().await
        && !dirty.is_empty()
    {
        let names: Vec<&str> = dirty.iter().take(10).map(|f| f.path.as_str()).collect();
        text.push_str(&format!(
            "\nNote: uncommitted changes in the worktree are not part of the pull request: {}",
            names.join(", ")
        ));
    }
    // The number is a string: A2A carries JSON numbers as floats (`7` would arrive as `7.0`).
    // `commit` and `verified` say what the gate saw: the pull request's head, and whether the
    // checks passed on exactly its code (the exporter's outcome contract, ADR 0087 slice E4).
    let data = json!({
        "url": pr.url,
        "number": pr.number.to_string(),
        "branch": pr.head,
        "repository": wt.repo().url,
        "commit": head,
        "verified": verified,
    });
    Ok(ToolOutput::text(text).with_artifact(Artifact::new(
        PULL_REQUEST_ARTIFACT,
        Some("application/json".into()),
        data,
    )))
}

/// What a pull request opened on unverified code says in its body.
const RED_NOTE_IN_BODY: &str = "\n\n> **Note:** the checks were not green for this exact code (failing, not run, or run \
     before the last change) when this pull request was opened. The requester \
     explicitly accepted that.\n";

/// What a pull request whose last check fails on the base commit too says in its body.
fn preexisting_note(record: &super::notes::CheckRecord, base_branch: &str) -> String {
    let base = record.base_commit.as_deref().unwrap_or_default();
    format!(
        "\n\n> **Note:** `{}` fails on `{base_branch}` too (`{}`), before this change. It is not \
         caused by this pull request, which does not fix it.\n",
        record.command,
        &base[..base.len().min(10)]
    )
}

/// What an update of an open pull request with unverified code says in a comment.
const RED_NOTE_IN_COMMENT: &str = "> **Note:** this update was added with checks that were not green for this exact code \
     (failing, not run, or run before the last change). The requester explicitly accepted \
     that.";

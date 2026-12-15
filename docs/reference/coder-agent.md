# The coder agent

Adam (the `coder` profile of `adam-agent`) is a general agent that answers and explains, researches with the tools it is given, writes documents and files, and plans before it acts on a large request ([ADR 0021](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0021-the-coder-is-adam-a-general-agent-that-can-code.md)). Its strongest path, and the one this page describes, turns a coding task into a pull request. A client sends "in repository X, do Y"; the agent
makes the change in a private git worktree (a slot of the run's workspace), runs the project's own checks
and opens a pull request. It is an `LlmAgent` with 20 tools of its own plus the screen's `questions`,
`show` and `ui_catalog`, the plan's `plan_work`, `plan_check` and `plan_add` (the plan is the conversation's state; tier `plan`) and, unless `LANGUAGE_SERVERS=off`, the three tools that ask a language server ([below](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#language-servers)), one extra completion rule, running on the durable runtime and served over A2A.
Crate README with every detail: [`crates/adam-coder`](../../crates/adam-coder/README.md).

Two read-only subagents, `explorer` and `reviewer` (`crates/adam-coder/agent/subagents/`), look at the same worktree
for it: tools find the workspace and the budgets of the **root run** (`ToolCtx::root_run_id`), so a child run shares them
([ADR 0021](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0021-the-coder-is-adam-a-general-agent-that-can-code.md)).

The model decides the order of the tools. **The tools enforce the rules**, so they hold even if the model
ignores its prompt.

## On this page

* [What it does](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#what-it-does)
* [The same flow as states](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#the-same-flow-as-states)
* [Rules in code](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#rules-in-code)
* [Continuing a task](#continuing-a-task)
* [Where state lives](#where-state-lives)
* [Images](#images)
* [What the person may do on a repository](#what-the-person-may-do-on-a-repository)
* [Secrets](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#secrets)
* [Limits and cancel](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#limits-and-cancel)

## Continuing a task

A rework is a new task that references a finished one ([A2A server](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#a-new-task-that-continues-a-finished-one)).
`prepare_workspace`'s `branch` is accepted only for a branch that a `commit_and_push` of that conversation
recorded for that repository; once checks pass, `open_pull_request` moves that branch to the run's commits,
which updates the same pull request. Details: [coder README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-coder/README.md#a-task-that-continues-a-task).

## Where state lives

Conversation, journal and run state are in Postgres. Under `WORKSPACE_ROOT` (default `/work`) are files: the
shared git mirrors (`<root>/git/`), the workspaces of runs (`<root>/workspaces/<run>/<slot>`) and the per-run
notes (`<root>/coder/<run>.json`: failures counted, last checks, pushed branches, grants), the **kept output** of long commands and MCP results (`<root>/outputs/<run>/<id>.txt`: scrubbed of the process's secrets, read with `read_output`, removed with the run) and the **images** the model sees (`<root>/images/<scope>/<sha256>.<ext>`, per conversation, [below](#images)). **Git is the durable
artifact**: a lost database loses the run ledger, not the pushed branches or the pull requests.

## What the person may do on a repository

With `PERSON_MODE` on and a lease key (`PERSON_LEASE_KEY_FILE` or `PERSON_LEASE_KEY`, [environment](environment.md)), the coder asks GitHub **as the person** before it touches a repository (ADR 0072, the second slice). The App's credential reaches more than the person does, so it is never the answer to "may they".

| Before | Needs | Tool |
|---|---|---|
| a clone, a fetch, the default branch | read (`pull`) | `prepare_workspace`, a reference checked out on first use |
| a commit and a push | write (`push`) | `commit_and_push`, `publish_scratch` |

1. The message's assertion is held in memory when the gate accepts it (`adam_person::PersonAccess::hold`). It is not in the context, the journal or a log.
2. The first check of a job redeems a lease of the person's token: `POST {PERSON_ISSUER}/thread-tools/{thread}/person/lease`, the lease key as bearer, the assertion as body. The token is kept in memory until 30 seconds before it ends, then leased again while the assertion lasts.
3. `GET /repos/{owner}/{name}` with that token says whether the person may. The tool refuses before anything is cloned or pushed, and says why in one sentence that names no token, key or host.

**Every doubt is a refusal, and nothing falls back to the App.** A run with no verified person; an assertion that is gone or was read by another process; a lease the orchestrator refuses (`lease_refused`, `job_over`, `not_linked`, `needs_relink`, `503`); GitHub that cannot be reached or rejects the token; a repository the person cannot see. A lease or GitHub that cannot be reached is `transient` (the run's step is tried again); the rest are permanent tool errors the model reports to the person.

Limits: the check works where the message is read and the tools run in one process (`ROLE=all`). In a split deployment the worker holds no assertion and refuses every check, so leave the lease key unset there until the assertion can travel (an open question in the pull request). `open_pull_request` and `create_repository` are not checked: the first follows a push that was, the second is the person's own consent form. Without a lease key nothing is asked, as before.

Tests: `crates/adam-coder/tests/person_access.rs`, `crates/adam-person/tests/access.rs`.

## Images

With `MODEL_INPUT_MODALITIES=text,image` (off by default, [environment](environment.md)) the coder's model is sent the pictures a person attaches and the ones `read_file` finds.

* **`read_file` of a PNG, JPEG, GIF or WebP** answers `` `shot.png` is an image (image/png, 120.0 KiB, 800×600), shown to you after this result `` and the image follows in the history. A file whose first bytes are not one of those four is read as before (a binary file is "not shown"; an SVG is text and is read). The same holds for a file of a reference slot: it is a read like any other, with the source `workspace`. For a model that cannot see, or a deployment that does not send the source `workspace` (`MODEL_IMAGE_SOURCES`), a PNG is the binary file it always was. An image over a limit is a line in the result, never an error ([the lines](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/errors.md#an-image-the-model-is-not-sent)). **`read_files` never offers an image**: a PNG in its `paths` is the binary file it is, one line (`<path>: is a binary file, N bytes, not shown`), and `read_file` shows it.
* **The bytes are on the volume**, not in the journal or the state: `<WORKSPACE_ROOT>/images/<scope>/<sha256>.<ext>` (`crates/adam-coder/src/images.rs`, `FileImages`). The scope is 32 hex digits of a SHA-256 of the conversation's id (of the root run's id with none), so a later task of the conversation still sees the first screenshot. Directories `0700`, files `0600` made with `O_EXCL`, no link followed, at most 64 MiB a scope and 4 MiB an image. **The hash is checked on the first read of a file in a process**: a command of the local environment runs as the same user and can rewrite a file, so the bytes are checked before they are used. The checked bytes are then kept in memory for the life of the process (64 MiB in all, oldest entry first) and later turns of the same scope send them without reading the file again; a file changed after that first read is not re-read (the checked bytes are sent), and the changed bytes are never sent. A file that cannot be read on that first read is the line "could not be loaded". Keeping an image **replaces** a file it would refuse to load (a hard link or other bytes a command planted under the image's name), so a planted file cannot make an image unloadable for good. Two worker processes on one volume may each overshoot a scope's 64 MiB by one image: the check and the write are made one at a time in a process only, as for kept output.
* **After the first step the bytes of an image are in no durable place but the volume**: not in the journal, not in the state, not in the stored record. The one exception is an MCP image of a server with `files: true`, which is also a file artifact and is journaled as every artifact is.
* **The janitor** sweeps scopes on their own, after the workspaces (`crates/adam-coder/src/janitor.rs`): the run that keeps images in a scope notes itself in it (`owner`, a run id), and the sweep asks the store about that run's conversation. A scope whose conversation **has an open run is never removed, whatever `SCRATCH_IDLE_DAYS` is (`0` included)**; one whose conversation has had no task for `SCRATCH_IDLE_DAYS` (7 by default; `0` keeps it only while a run is open) goes, with or without a workspace. A scope no note leads anywhere (no note, a run the store does not know that is not its own, a note that does not lead to the scope) goes when nothing in it was written for 30 days (`IMAGE_SCOPE_BACKSTOP`). When the store cannot answer, the scope stays.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md):

- [What it does](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#what-it-does)
- [The same flow as states](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#the-same-flow-as-states)
- [Rules in code](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#rules-in-code)
- [Secrets](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#secrets)
- [Limits and cancel](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#limits-and-cancel)

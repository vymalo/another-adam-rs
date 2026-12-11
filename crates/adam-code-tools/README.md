# adam-code-tools

The file and command tools of an adam-rs agent, as a library
([ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md), decision 7). They move here
from [`adam-coder`](../../crates/adam-coder/README.md) in steps, behind a `CodeWorkspace` port that the coder
implements over its worktrees and a host can implement over a person's own directory (slice 7).

## Where it sits

Below the coder and above [`adam-workspace`](../adam-workspace/README.md), which it uses without the GitHub adapter
(now the crate `adam-code-host-github`): the GitHub code host and the App's credentials stay the coder's. It depends on `adam-llm-agent` and
`adam-runtime`, not on the `adam` facade, so it does not bring `adam-assembly` and its HTTP client. Unix only for
now: the commands run through a login shell and kill a process group (Windows is slice 8).

It holds what the tools are built on and, so far, the tools that read: `list_files`, `find_files` and
`search_files` (`find`; over a person's own directory they walk it when git cannot list its files), then `read_file` and `read_files` (`files`), and three that write, `write_file`, `edit_file`
and `apply_patch` (`files`). The commands have their port, `CommandWorkspace` with the guard of a command, and the
plumbing `run_command` and `run` share (`commands`, `output`); `run_command` (`inspect`) and `run` (`make`) are here. The
background commands (`start_command`, `stop_command`, `list_commands`), `run_checks` and the worktree's `Snapshot` and its
restores are still the coder's. `adam_coder::tools::{shell, sandbox, access}`, `adam_coder::redact` and
`adam_coder::tools::gitcli` re-export these modules, and the coder's `tools::output` and `ToolEnv::run` delegate to them, so the coder's API and its tests are unchanged.

## Breaking changes

* `CodeWorkspace::after_write` is a **new required method** of the trait: every implementation must add it (the coder's
  `ToolEnv` and the testkit's `DirWorkspace`, this repository's only ones, have it). One that has nothing to do after a
  write returns `Ok(String::new())`.

* `CommandWorkspace::guard` and `CommandWorkspace::after_run` are **new required methods** (step 5c-1): every
  implementation of `CommandWorkspace` must add them (the coder's `ToolEnv` and the testkit's `DirWorkspace`, this
  repository's only ones, have them). One that watches nothing returns `Ok(Box::new(Unwatched))` and `Ok(String::new())`.
  `refusal_note` and `missing_tool_answer` are provided.

* `ShellOutcome` has a new field `stopped: Option<Stopped>` and `RunError` two new variants, `Busy(Refused)` and
  `Confine(ConfineError)` (ADR 0065 slice 3): a literal `ShellOutcome` needs `..Default::default()`, and a `match` over
  `RunError` needs the two arms (`commands::run_error` maps them: `Busy` is a retryable `RateLimited` tool error, so a
  busy pool never fails a run). `CommandWorkspace::governor` is **provided** (default `None`), so no implementation breaks. `PersonDir::with_governor` attaches one to the local agent's directory: with `adam_confine::Sandbox` as its `Confine` the commands run in the sandbox of ADR 0116 (and are refused when it cannot be made).

**Not a break:** `CommandWorkspace` itself (step 5b) was additive: an implementation of `CodeWorkspace` alone is
unchanged; only a workspace that serves commands implements it.

## The process pool and the OS limits

`governor::Governor` pairs an `Admission` with a `Confine`. A workspace that returns one from
`CommandWorkspace::governor` has every command of `commands::run` take one seat of `Pool::Processes` (waiting up to
`governor::WAIT`, a minute, then `RunError::Busy`), run **confined** to `limits_of(&budget)` (the budget's memory and CPU
for one command, and `FILE_SIZE_MAX`, 4 GiB, for one file), and have its seat held until the process is gone. The
conversation the seat counts under is the root run. A command the operating system stopped for a limit is **not an
error**: `ShellOutcome::stopped` is set, `render` says `stopped: memory limit 2 GB (the command was killed)`, and the run
goes on. Only commands that run in this container are governed (`EnvKind::Local`): a run pod has its own limits.
`shell::run_in` itself is unchanged and ungoverned; `shell::run_timed_governed` and `run_captured_governed` take the
`Governed` the tools pass.

A process that outlives its call (a background command, a language server) takes its seat with `shell::seat_of`
(`RunError::Busy` when none frees) and starts with `shell::spawn_seated(prepared, governor, seat, stdin)`, which
returns the child and a `Hold`. Dropping the `Hold` kills the process group, stops the scope and only then gives the seat
back; a caller keeps it until the process and its descendants are gone. **New public items, nothing breaks:** `Hold`,
`seat_of`, `spawn_seated`.

`shell::group_members(group)`, `kill_leftovers(group)` and `kill_group_blocking(pid)` read `/proc` for the members of a
process group and SIGKILL them (through the shell's `kill`, as this crate forbids `unsafe`): what a process leaves after its leader
ends, and what a `Drop` kills without a runtime. They moved here from the coder's `tools::background` so that
[`adam-lsp`](../adam-lsp/README.md) can use them. **New public items, nothing breaks.**

## Features

| Feature | What |
|---|---|
| `test-util` | `find::search_files_in`, `files::read_in`, `files::write_in`, `files::edit_in`, `GitAt::plain(dir)` (discover the repository from the directory), `GitAt::refused(dir)` and `GitAt::refused_at(root)`, for the tests of a crate that uses the tools; off by default. **Only ever a dev-dependency**: `plain` finds the repository through the `.git` a run's commands write, which the pin exists to prevent |

## Tests

Next to the code: `shell.rs` (the cwd confinement, the timeout that kills the group, the output cap, the
missing-tool recognition, a run in a session of the caller's own), `find.rs` (the three tools' pages, limits, order, escapes and what a search cannot tell of a secret: the coder's tests, moved), `files.rs` (a read's pages, its one pass over a file, the old range names, a long line cut, a binary file or a directory not read, a read out of time, the closest paths, and paging that reassembles the file, a property test; a write that creates its parents, replaces, keeps the mode and leaves nothing behind, the 1 MiB limit, no write through a link, a file a read holds left whole; an edit once or everywhere, its tolerance of line endings and trailing blanks and the exact spans it replaces, the closest region of a miss, two places refused, what it cannot edit; the paths `git apply --numstat -z` names, a symlink or submodule mode in its summary, the files of a patch listed with a limit, and a patch applied by the git of the sandbox (`apply_sandbox_tests`, which needs `adam-workspace`'s `test-util` as a dev-dependency): the coder's tests, moved), `confine.rs` (the rule on both uses: an empty path, `..`, an absolute path, `.git` in any case and not `.github`, a link to a file or a directory outside, an absolute link, one that goes up past the root and one that comes back, a link to `.git`, a write through any link, a root that is a link or a file, a directory written as a file; `locate_for_write` checking the path itself; the coder's tests, moved. The races, a slot or a directory swapped while a tool works, are the coder's `swap_tests`, which swap its slots), `output.rs` (a long output's head and tail cut at line ends, its view with the id, a line the command printed that cannot forge the kept line, an output that could not be kept, a short one shown whole: the coder's tests, moved; `OutputMode::of` for each value and a wrong one, the one line of a success and its pointer, a cut keep said, the output shown for a failure, a timeout, a refused keep or `full`, and `(no output)`; `settle` and `commands::run` over a workspace are the testkit's `command_cases`), `inspect.rs` (a result says how the command ended without calling it a failure; the refusal of a changed worktree says what happened and where changes go: the coder's tests, moved; `run_command` over a scripted workspace, each verdict's text and progress line, is the testkit's `tests/run_command.rs`, and its answers in the coder's worktrees are pinned by the coder's `tests/command_results.rs`), `make.rs` (the changes listed from `git status` with a rename counted once (staged or not), many cut and counted, none said as ignored or back as `HEAD` has them, and no answer from git said as such; a refusal of a command that touched git says everything was undone and where commits go; one after which git could not be read does not say it changed git: the coder's tests, moved; `run` over a scripted workspace is the testkit's `tests/run.rs`), `git.rs` (the listing: tracked and untracked merged and sorted by bytes, a `.git` of any case left out, a name that is not UTF-8, too many paths or bytes stops `git`, no path of this machine in what `git` said) and `redact.rs` (every position of a split secret,
the Base64 forms, clones that share what is added later, the one-pass scrub against the sequential one, a megabyte
against 650 needles). `cargo test -p adam-code-tools` (needs `git`); nothing needs a database.

## See also

[`adam-code-tools-testkit`](../adam-code-tools-testkit/README.md) (the conformance cases of `CodeWorkspace`),

[`adam-coder`](../../crates/adam-coder/README.md) (the tools that use these), [`adam-workspace`](../adam-workspace/README.md)
(the environment a command runs in), [ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md).

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-code-tools/README.md):

- [API at a glance](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-code-tools/README.md#api-at-a-glance)

## The step of a command that did not pass

A command that ran and did not pass is still a **result** for the model (`ToolOutput::is_error` stays
`false`), and `run` marks any such command `ToolOutput::failing_step()`, so its step is drawn failed instead of completed; `run_command` (a look) does so only for a timeout, a stop, a signal or an exit of 2 or more, since exit 1 is often a look's answer (`grep` found nothing). A workspace
may let a call ask for more time than a call that asks for none gets (`CommandWorkspace::most_timeout`, `PersonDir::with_most_timeout`,
`output::timeout_within`).

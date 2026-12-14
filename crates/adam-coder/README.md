# adam-coder: the `coder` profile of `adam-agent`

Adam, the general agent of adam-rs, over A2A, run by [`adam-agent`](../../bin/adam-agent/README.md) with `ADAM_PROFILE=coder`
(ADR 0109, decision 7; this crate is a library and has no binary of its own). It answers and explains, researches with the tools it is given, writes
documents and files, plans before it acts on a large request, and takes a coding task to a verified pull request
([ADR 0021](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0021-the-coder-is-adam-a-general-agent-that-can-code.md)). The crate and the image keep the name `coder`; the binary is `adam-agent`.

Given "in repo X, do Y" it

1. prepares a git worktree of X in the run's workspace (`adam-workspace`; a workspace holds several repositories, and
   a task that names none starts in a **scratch project** that is published to the repository the person names later),
2. makes the change itself, call by call (`read_file`, `write_file`, `edit_file`, `apply_patch`),
3. runs the project's own checks, at most `MAX_CHECK_CYCLES` failing cycles (`SCRATCH_CHECK_CYCLES` in a scratch project),
4. commits, pushes and opens a pull request, and
5. streams progress throughout and reports the check results, the branch and the pull request as artifacts.

**Requirements.** `git` 2.42 or later in the coder image (and in the `git-sandbox` container, which runs the same image):
the snapshot a command takes scans the refs with `git for-each-ref --exclude` (2.42), and an older git makes those calls
refuse with a message that names the version.

It is durable (every model and tool step is journaled by `adam-runtime`, so a
restarted worker replays instead of repeating a side effect) and addressable
(an A2A 1.0 server from `adam-a2a`, backed by `adam-a2a-runtime`). By default one
process serves A2A and runs the workers; replicas share one Postgres. `ROLE` splits
the two halves into separate processes (see [Roles](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-coder/README.md#roles)); a control plane
needs no model or GitHub configuration.

**The language-server client is its own crate.** `file_diagnostics`, `find_definition` and `find_references` are declared
here (`tools::lsp`), with the names, schemas and descriptions the model reads; the client they call (the table of servers, the
JSON-RPC, the position mapping and the server registry) is [`adam-lsp`](../../crates/adam-lsp/README.md), and
`tools::lsp::{position, rpc, server, table}` re-export it. `adam-lsp-script`, the scripted server of the tests, stays here.

**The tools are moving to a library.** The file and command tools become
[`adam-code-tools`](../../crates/adam-code-tools/README.md), behind a workspace port, in steps
([ADR 0047](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0047-adam-rs-can-be-embedded-in-an-application.md), decision 7). Moved so far: running a
command (`tools::shell`), its sandbox meter (`tools::sandbox`), the tools' access scopes (`tools::access`), the
`Redactor`, `GitAt` with the file listing (`tools::gitcli`, whose git writes and restores stay here) and the paths' confinement
(`tools::files::confine`). These paths re-export the library, so nothing that names them changes. The first tools on the
port are `list_files`, `find_files` and `search_files`, then `read_file` and `read_files`, then `write_file` and
`edit_file`, then `apply_patch`: `tools::find` and `tools::files` still declare them (their descriptions are what the model reads, pinned by
`tests/tool_specs.rs`) and `adam_code_tools::find` and `adam_code_tools::files` do them. What follows a write (the check
epoch moved, "Run the checks again before you commit.", the note of a published scratch project) is the coder's
`CodeWorkspace::after_write` in `src/tools/workspace.rs`, pinned by `tests/write_results.rs`. The commands have their port,
`CommandWorkspace`, which `ToolEnv` implements in the same file (the run's environment, `CHECK_TIMEOUT_SECS` and
`CHECK_OUTPUT_TAIL_BYTES`, the kept files): `ToolEnv::run` and what a command shows and keeps (`tools::output`) are
`adam_code_tools::commands` and `adam_code_tools::output`. `run_command` is declared in `tools::inspect` and done by
`adam_code_tools::inspect`, and `run` is declared in `tools::make` and done by `adam_code_tools::make`; their guard is the
coder's `SlotGuard` (`src/tools/workspace.rs`), over the worktree's `Snapshot`, which stays in `tools::inspect`: its
refusals (the worktree cannot be read, `HEAD` off the run's branch), its verdicts after the command (unchanged, files
changed, undone, unreadable), the note on the commands that keep running in the slot (`refusal_note`) and the answer to a
missing tool are `ToolEnv`'s `CommandWorkspace` methods; `ToolEnv::after_run` (the check epoch moved, the note of a
published scratch project) follows each `run` that ran, once, before its guard is settled. `tools::gitcli::status_text`
is `adam_code_tools::git::status_text`, re-exported. Both tools are pinned by `tests/command_results.rs`. `Redactor::from_config` is the
coder's own trait, `RedactorFromConfig`, re-exported at the crate root.

`use_repository_environment` (`tools::environment`) also runs the repository's `onCreateCommand`, `postCreateCommand` and
`postStartCommand` in the new pod. They run once per pod, in 10 minutes in all. `ToolEnv::session` runs them again for a pod
the idle sweep made again. The code is `tools::lifecycle`, and `tests/repository_environment.rs` pins it.

The setup survives a coder restart (ADR 0052, amended). The run's notes hold the record, `RunNotes::setup`
(`tools::notes::SetupNote`), on the volume. It names the plan's image, slot, file and file digest, and a state: `pending`,
`running` or `done` in a pod instance. The coder writes it before it touches the pod, before the first command and after the
last. If it cannot write the record before the commands, it refuses the call and runs nothing. `ToolEnv::session` and the tool
read the record once per process (`ToolEnv::restore_setup`). They read the plan again from the repository's file and tell the
environment the image and variables again. `done` in the pod that is there runs nothing. `done` in a pod that is gone, or
`pending`, runs the commands once. `running` in the pod that is there makes the pod again (`Environment::release`, then the
choice again). The commands then run in the new pod, because the dead process may have left a command in the old one. A file whose
digest changed while the coder was down is not the recorded plan, so the changed-file rule decides at that call. `off: true`
clears the record. There is no new trait method and no new RBAC. The notes file gains the optional field `setup`, and older
notes load unchanged. Tests (`tests/repository_environment.rs`): `a_restart_after_the_setup_does_not_run_it_again_and_the_plan_is_known_again`,
`a_restart_in_the_middle_of_the_setup_makes_the_pod_again_and_sets_it_up_once`,
`a_restart_between_the_choice_and_the_first_command_runs_the_commands_once`,
`a_file_that_changed_while_the_coder_was_down_takes_effect_at_the_first_call_after_it`,
`a_file_that_is_refused_after_a_restart_fails_closed`, `going_off_clears_the_record_so_a_restart_brings_nothing_back`,
`a_restart_after_the_default_dev_container_knows_it_again` and `a_run_whose_record_cannot_be_kept_refuses_the_setup_and_runs_nothing`;
`setup_record_round_trips_and_old_notes_load` in `tools::notes`. The test fake gains `FakeEnvironment::instance_after_release`
and `Fixture::restarted`.

A repository with no `devcontainer.json` may opt in to the deployment's default dev container (ADR 0052 slice 7b). Its
`.adam/environment.json` holds `{"workspace": true}`, and `use_repository_environment` then runs the `workspace` image the
deployment pins by digest (`RUN_POD_WORKSPACE_IMAGE`, `Environment::workspace_image`), with no command and no variable. The
repository's own `devcontainer.json` always wins. With no opt-in nothing changes. An opt-in on a deployment that pins no
image is refused, naming the variable; a value that is not `<name>@sha256:<64 hex digits>` is a startup error (exit 78).

The file's `containerEnv` and `remoteEnv` become variables of the run pod (`Environment::set_variables`). A repository may add
variables and may never replace one. `ToolEnv::reserved_variables` lists the names it may not set. They are the pod template's
own, what the run environment reserves (`adam_workspace::DENIED_ENV` and `LD_*`), the secrets the checks hide
(`HIDDEN_FROM_CHECKS`), and what the coder's children need (`NEVER_HIDDEN` and `LC_*`). One collision refuses the whole set,
names the variable, and touches nothing. No value reaches a result, a log or an error: the result lists the names.

A file that changed takes effect at the next tool call that asks for the run's session (`ToolEnv::session`). It never takes
effect by itself. That call reads the plan again, replaces the pod and runs the commands in the new one. A refused file fails
that call closed and leaves the pod alone.

```mermaid
sequenceDiagram
  participant O as Orchestrator (A2A client)
  participant S as adam-coder (A2A server)
  participant R as Runtime + workers
  participant M as Model (OpenAI-compatible)
  participant W as Worktree
  participant G as Git remote + GitHub
  O->>S: SendStreamingMessage "in repo X, do Y"
  S->>R: start run (task id = run id)
  loop until the model stops
    R->>M: next turn
    M-->>R: tool calls
    R->>W: prepare_workspace / read_file, write_file, apply_patch / run_checks
    R-->>O: progress (status updates)
  end
  R->>G: commit_and_push (with pull_request), or open_pull_request
  R-->>O: artifacts (checks, branch, pull_request) then completed
```

## Plugins

The coder registers one compiled plugin, `audit` (`src/audit.rs`, ADR 0050 slices H6a and H6b), through
`AgentDef::plugin` in `CoderAgent::try_from_def_with_hooks`, the path every host uses. A folder lists it as
`plugins: [audit]`; a folder that does not runs no audit, and any other name is `Error::UnknownPlugin`, exit 78.

* **What it does.** It is `adam_plugin::Audit` over `audit::LogSink`. Each observed event is one JSON line in the process's
  log. The target is `adam_audit` (`audit::TARGET`), the message is the static `audit event`, and the line is the field `line`.
  The field `truncated` is `true` when a line past 256 KiB was cut. The events are the bounded, scrubbed ones the loop built.
  The `chat` profile registers the same plugin.
* **OTLP.** With `OTEL_EXPORTER_OTLP_ENDPOINT` set, the logs layer of `adam-otel` also exports the record, with `line` and
  `truncated` as attributes (`adam_otel::logs::AUDIT_TARGET` is `audit::TARGET`). With no endpoint the process log is the only sink.
* **What it does not do.** It is an observer. It never allows, refuses or rewrites a call, so losing it neither lets a call
  through nor stops one. What it records is what a guard did: a call a hook program of `ADAM_HOOKS_FILE` refused is a
  `tool.denied` line with the program's reason.
* **No variable.** There is no new key; `RUST_LOG` decides whether `info` lines reach either sink.
* **Tests.** `src/audit.rs` covers the sink: one record per line, a cut line says so, the plugin decides nothing. `tests/plugins.rs` has `a_folder_may_list_the_audit_plugin`,
  `a_folder_that_lists_no_plugin_runs_none`, `a_name_nobody_registered_is_an_invalid_configuration` and
  `the_audit_line_of_a_refused_push_names_the_tool_and_the_reason`. `an_audit_event_reaches_an_otlp_log_exporter` (in `src/audit.rs`) uses an in-memory exporter. `dev/hooks-e2e.sh` runs it on the dev stack.
* **The dev stack's veto.** `tests/dev_hooks.rs` runs `dev/hooks/no-git-push.sh`, the program of `ADAM_HOOKS_FILE` on the
  dev stack, through the real adapter (`adam_service::HooksSettings`). Every way to push (`commit_and_push`,
  `publish_scratch`, a `run_command` or `run` that names `git` and `push`) gets a refusal with a reason. Other calls go on.
  The arguments of a call cannot steer the program. A program that is not there does not start the process.

## Images

With `MODEL_INPUT_MODALITIES=text,image` (off by default) `read_file` of a PNG, JPEG, GIF or WebP answers `` `shot.png` is an image (image/png, 120.0 KiB, 800×600), shown to you after this result `` and the picture follows in the history; an SVG is text and a file that is not one of the four is read as before. An image over a limit, or a source (`workspace`) the deployment does not send, is a line (or the binary notice) and never an error. The bytes are `<WORKSPACE_ROOT>/images/<scope>/<sha256>.<ext>` per conversation (`FileImages`, `src/images.rs`: private, no link followed, 64 MiB a scope, **the hash checked on the first read of a file in a process**: a file changed after that is not re-read, the checked bytes are sent), never in the journal or the state after the first step; keeping an image replaces a file planted under its name that would be refused at load (the check and the write are made one at a time in a process, so two worker processes on one volume may each overshoot a scope by one image, as for kept output); the run that keeps images in a scope notes itself in it (`owner`), and the janitor sweeps scopes on their own: one whose conversation has an open run stays whatever `SCRATCH_IDLE_DAYS` is (`0` included), an idle one goes with or without a workspace, and one nobody can place goes after 30 days (`IMAGE_SCOPE_BACKSTOP`). `without_untrusted` drops the lines the system adds about a picture, a file or a link (`is_system_line`), so they name no repository and answer no form. `Sweep` gains the field `images`. **An image is not scrubbed** ([Secrets](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#secrets)). Tests: `read_file_of_a_png_is_an_image_for_a_seeing_model`, `a_rewritten_image_file_is_refused_by_its_hash`, `file_images_conformance`, `images_go_with_an_idle_conversation`.

## Signing

The `coder` profile of `adam-agent` signs as every profile does (ADR 0109): with `LEAF_SOURCE` set, the process holds
a leaf of its own in memory, `/readyz` follows it, and `MODEL_AUTH=leaf` signs each model call in process
([the settings and the wire](../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications.md#the-processs-own-leaf-and-the-signature-of-a-model-call)).
The binary exits 78 on any `TURN_*` or `RUN_CERT_*` setting (env, or `signing.turn.*` and `run_cert.*` in the file),
naming it. Every model call also carries the person's `Prompt-User-Signature` and `Prompt-Binding` from the message's
`prompt-statement/v1` entry
([the calls](../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications.md#the-persons-signature)).
`tests/config_table.rs` proves the refusal on every role (`a_retired_signing_setting_is_refused_on_every_role`).

## A mirror for each person

With `PERSON_MODE` `optional` or `required`, `ToolEnv::workspaces_for(ctx)` gives each verified person their own git mirrors
(`git/p-<label>/...`). A run with no verified person gets a permanent error and no mirror: no fallback to the shared one. With
`off` nothing changes. See [the page](../../.agents/docs/reference/person-mirrors.md). Tests: `tests/person_mirrors.rs`.

## Errors

The library errors it composes are classified (see
[`adam-error`](../../crates/adam-error/README.md)); this crate adds `ConfigError`
(`Invalid`: the same environment never works; it lists every problem and never
a secret). A component of the process that stops while still needed (the server
or the workers) is an `adam_host::HostError`, which names the component and is
`Internal`.

A failure ends the process with one structured log line, `adam-coder failed`
(JSON on stdout, fields `error`, the whole scrubbed cause chain, and `code`),
and nothing on stderr. The exit code (`src/exit.rs`, `exit_code`) comes from
walking the `anyhow` chain from the outside in and taking the first match (the walk is
`adam_service::exit_code_with`, which knows the errors of the service; `src/exit.rs` adds the coder's own, a
workspace, the agent files and their assembly):

| Exit code | Meaning | Root cause |
|---|---|---|
| 0 | clean shutdown after SIGTERM or Ctrl-C (on Windows: Ctrl-C, Ctrl-Break, console close, logoff or shutdown) | not an error |
| 78 (`EX_CONFIG`) | configuration; do not restart | `ConfigError`, or an `Invalid` `StoreError`, `OpenAiConfigError`, `WorkspaceError` or `RuntimeError` |
| 69 (`EX_UNAVAILABLE`) | a dependency is unreachable; restart later | a `Transient`, `RateLimited` or `Conflict` one of those, such as Postgres at boot |
| 71 (`EX_OSERR`) | the OS refused something | an `io::Error` with no typed error above it: a listener that cannot bind |
| 70 (`EX_SOFTWARE`) | internal | `HostError` (a component stopped, panicked or ended before shutdown, whatever its own cause), a panicked task, or a `Corrupt` or `Internal` typed error (including `OpenAiConfigError::Client`) |
| 1 | anything else | for example `NotFound`, `Rejected`, `Unauthenticated` (a bad `GITHUB_TOKEN`, or a refused App) or an untyped error |

The typed errors it looks for are `StoreError`, `OpenAiConfigError`,
`WorkspaceError`, `RuntimeError`, `HostError`, `AgentFilesError` and the assembly's (including an MCP server
that is down: 69). Because the walk goes
outside in, an unreachable Postgres is 69 although an `io::Error` is at the
bottom of its chain. The values are BSD `sysexits.h`'s, *unverified* (from
memory).

At run time, tool failures are flattened once where they cross to the model:
a `WorkspaceError` or `AcpError` becomes `ToolError::Transient` when
`is_retryable()` and `ToolError::Permanent` otherwise, with the chain printed
once (`adam_error::report`) and then scrubbed.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-coder/README.md):

- [Tools](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-coder/README.md#tools)
- [Configuration](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-coder/README.md#configuration)
- [Export](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-coder/README.md#export)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-coder/README.md#tests)
- [Live smoke test (manual, not run in CI)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-coder/README.md#live-smoke-test-manual-not-run-in-ci)
- [Configuration file](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-coder/README.md#configuration-file)

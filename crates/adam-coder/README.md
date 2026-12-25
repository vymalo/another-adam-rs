# adam-coder

The `coder` profile of [`adam-agent`](../../bin/adam-agent/README.md) (`ADAM_PROFILE=coder`, ADR 0109):
the general agent of adam-rs over A2A. This crate is a library. It answers, researches, writes
documents, and takes a coding task to a verified pull request (ADR 0021).

Given "in repo X, do Y" it prepares a worktree, edits, runs the
project's checks (at most `MAX_CHECK_CYCLES` failing cycles), pushes and opens a pull request.

Its helpers `explorer` and `reviewer` are subagent sessions (ADR 0045). The `reviewer` is `sealed`: it stays open after
its report, the coder sends it a second round with `subagent_send` and closes it with `subagent_close`.

As a GitHub App the coder commits as the App's bot (`<slug>[bot]`) and publishes through the git data API, so
every commit is signed by GitHub (*Verified*); there is no switch (`CoderSettings::signed_commits`).

![One coder run: the orchestrator sends the task, the runtime loops model turns and tool calls on the worktree, then pushes and reports.](docs/run.svg)

It is durable (`adam-runtime` journals every model and tool step, so a restarted worker replays) and
addressable ([`adam-a2a`](../adam-a2a/README.md), [`adam-a2a-runtime`](../adam-a2a-runtime/README.md)).
One process serves A2A and runs workers; replicas share one Postgres. `ROLE` splits them.

**Needs** `git` 2.42 or later in the image. CPU guard (draft): [guide](../../docs/how-to/turn-on-the-cpu-guard.md).

| Page | Covers |
|---|---|
| [Tools](docs/tools.md) | the move to `adam-code-tools` |
| [The files a run changed](docs/files-changed.md) | the `files_changed` artifact |
| [Repository environment](docs/environment.md) | lifecycle, restart record |
| [Audit and images](docs/audit-and-images.md) | the `audit` plugin, pictures |
| [Exit codes](docs/exit-codes.md) | errors, `sysexits` |

With `LEAF_SOURCE` the process signs model calls itself (`MODEL_AUTH=leaf`;
[settings](../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications-05.md#the-processs-own-leaf-and-the-signature-of-a-model-call)).
Any `TURN_*` or `RUN_CERT_*` setting exits 78. With `PERSON_MODE` on, each verified person gets
their own git mirrors ([page](../../.agents/docs/reference/person-mirrors.md)).
`CoderAgent::admission` gives the process pools the agent asks; `serve` reports them as `resources/v1` (ADR 0117).

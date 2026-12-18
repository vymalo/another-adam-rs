# adam-hook-exec

The `adam-hooks/1` adapter (ADR 0050, slice P1): a **program** on stdio behind the `Plugin` trait. A compiled plugin is code in the process. This crate lets an operator add a policy without a build.

Each configured deciding point becomes one `event` request, each subscribed event one `observe` request. The program answers one JSON line with a verdict: `continue`, `rewrite`, `deny`, `ask` or `stop`. The step records it, so **a replay asks no program again**. Wire format: [the protocol page](../../docs/reference/hooks-protocol.md).

## API

- `HookExec::start(Config)` starts the program in a private directory, says hello and checks the answer. It fails with `Error::Spawn`, `Hello`, `Protocol`, `Malformed` or `Config` (a binary exits 78).
- `Config`: the program and arguments, `applies_to` agents, working directory, `Points`, scrubber and deadline (2 s by default, at most 30 s). Extra variables go on top of `SAFE_VARS`: a plain upper-case name, never `PATH` or `LD_*`.
- `Points`: the `DecidePoint`s (`message.received`, `tool.before`, `tool.after`, `model.request`, `compaction.before`, `run.ending`) and observed events (an exact name, `ns.*` or `*`).
- `Error` carries an `adam-error` class: a broken start or line is `Invalid`, a missed deadline or dead program is `Transient`, an action is `Unsupported`.

[The rules](docs/rules.md) say how it fails and what the program may see. Tests are on [their page](docs/tests.md).

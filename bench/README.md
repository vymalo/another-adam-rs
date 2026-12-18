# bench: a benchmark harness for adam-coder and OpenCode

Runs the same tasks through `adam-coder` and OpenCode on one model in two arms. It grades in a pristine image and reports pass rates with intervals and cost. Decision: ADR 0048.

**Built (4 of 4 pull requests).** It has: meter, cost, cap, ledger, guards, statistics, report. It has task sources, lint, selection, grading by patch replay. It has the stack, both drivers, the runner, `doctor`, the dry run, `pilot`, `run`, `regrade`. 
Node 22 or later, no dependencies.

**The dry run, stack and coder probe ran on the host's Docker (2026-11-19). Nothing that needs a real model endpoint, a model key or two slots has.** See [unverified](docs/tests-and-what-is-unverified.md).

## The guide

- [What it never holds](docs/what-it-never-holds.md)
- [Configuration](docs/configuration.md)
- [How a run goes](docs/how-a-run-goes.md), [resume](docs/resume-the-ledger.md)
- [The meter and the money](docs/meter-and-money.md)
- [Tasks](docs/tasks.md)
- [Grading](docs/grading.md) and [what the host trusts](docs/what-the-host-trusts.md)
- [Files](docs/files.md)
- [The stack](docs/the-stack.md), [the agents](docs/the-agents.md), [OpenCode V2](docs/opencode-v2.md), [agent variants](docs/agent-variants.md)
- [The shared system prompt](docs/the-shared-system-prompt.md), [its substitutions](docs/the-shared-prompt-substitutions.md)
- [The runner, the pilot and the run](docs/the-runner-pilot-and-run.md)
- [bench doctor and the dry run](docs/doctor-and-the-dry-run.md), [tests and what is unverified](docs/tests-and-what-is-unverified.md)

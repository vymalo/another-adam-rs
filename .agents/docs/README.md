# Docs for agents

For people: [`docs/`](../../docs/README.md). This tree holds what a coding agent needs to change adam-rs and check
the change. That is procedures, invariants to verify, evidence, and how to run the gates. It is not published. The convention
is [ADR 0079](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0079-docs-for-people-and-docs-for-agents-live-apart.md). The entry point is
[`CLAUDE.md`](../../CLAUDE.md).

A page here that has a page for people sits at the same relative path, and the two link to each other. The folders are the
Diátaxis modes of [ADR 0100](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0100-docs-follow-diataxis-plain-language-and-a-context-budget.md): `how-to/`,
`reference/` and `explanation/`. The evidence behind an ADR moved with the ADRs, which the maintainers keep privately (`NNNN-*.agent.md` beside each ADR).

| Page | For people | What it holds |
|---|---|---|
| [Commands and checks](reference/commands.md) | [Testing](../../docs/how-to/testing.md) | the commands CI runs, the database test rule and the commit rules |
| [Writing docs](how-to/write-these-docs.md) | [Write these docs](../../docs/how-to/write-these-docs.md) | the split, which page a change updates, how to write a page for people, what `docs-check` checks |
| [Skills](how-to/install-the-adam-skills.md) | [Install the adam skills](../../docs/how-to/install-the-adam-skills.md) | the skills this repository provides, how consumers install them, how to write and keep one |
| [Concepts: the evidence](explanation/concepts.md) | [Concepts](../../docs/explanation/concepts.md) | where the code defines each term of the [glossary](../../docs/architecture/12-glossary.md) |
| [Architecture: the evidence](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/architecture.md) | [Architecture](../../docs/architecture/README.md) | what was verified, when and how, and what is still unverified |
| [Releases: the procedure and the evidence](how-to/releases.md) | [Deploy and check a release](../../docs/how-to/releases.md), [How a release happens](../../docs/explanation/how-a-release-happens.md), [Release artifacts](../../docs/reference/release-artifacts.md) | the files of the release flow, the invariants to check, how to read a release's digests and rehearse a release, and what stays unverified until a tag |
| [Upgrade an adam deployment: evidence](how-to/upgrade-an-adam-deployment.md) | [Upgrade an adam deployment](../../docs/how-to/upgrade-an-adam-deployment.md) | the commands to name A and B, the pin by digest, the migration code and the schema versions |
| [The egress proxy and run-pod network: evidence](how-to/egress-and-run-pod-network.md) | [The egress proxy and the network of run pods](../../docs/how-to/egress-and-run-pod-network.md) | the commands to read the proxy and its policies, and where the chart renders each rule |
| [Read a stuck run: queries](how-to/read-a-stuck-run.md) | [Read a run's state when it is stuck](../../docs/how-to/read-a-stuck-run.md) | the read-only queries on the run store and the code each claim stands on |
| [Embed adam in an application: the evidence](how-to/embed-in-an-app.md) | [Embed adam in an application](../../docs/how-to/embed-in-an-app.md) | where the engine's approvals are in the code, the invariants to check, and each proof with the change it was seen failing against |
| [Troubleshoot by error class: evidence](how-to/troubleshoot-by-error-class.md) | [Troubleshoot by error class](../../docs/how-to/troubleshoot-by-error-class.md) | where each class's retry, A2A code and exit code is decided |
| [Export runs for training: invariants and evidence](how-to/export-runs-for-training.md) | [Export runs for training](../../docs/how-to/export-runs-for-training.md) | which fields of a run the exporter reads, what is cleaned and pseudonymised, which runs it reaches, the gates and the tests |
| [Message parts: rules to check](reference/message-parts.md) | [Message parts](../../docs/reference/message-parts.md) | where a data part is written as a marked line and a `Say` of parts is built, and the test behind each claim |
| [Errors: rules to check](reference/errors.md) | [Errors](../../docs/reference/errors.md) | the rules every error enum keeps |
| [Mixed batches: rules to check](reference/mixed-batches.md) | [Mixed batches](../../docs/reference/mixed-batches.md) | the invariants and evidence of the mixed batch collector and manifest |
| [Agent files: the decisions to keep](reference/agent-files.md) | [Agent files](../../docs/reference/agent-files.md) | the owner's decisions behind the folder format |
| [Child runs: the tests](reference/child-runs.md) | [Child runs](../../docs/reference/child-runs.md) | the test of every failure interleaving, and how the tests make each happen |
| [Hook programs: the invariants](reference/hooks-protocol.md) | [Hook programs](../../docs/reference/hooks-protocol.md) | the invariants of the stdio adapter, the test behind each claim, and what is not built (P2, H1d) |
| [Observability: the emitted instruments and the dashboards](reference/observability.md) | none | the catalogue a dashboard panel is held to, the closed labels, how a metric or a dashboard is added, and the gates that fail on drift |
| [ADR 0081: the evidence](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md) | [ADR 0081](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0081-an-agent-keeps-a-self-improvement-memory-near-it-and-what-holds-becomes-the-deployments-memory.md) | the paper, the code the memory decision was checked against, the draft's values and the proof of each slice |
| [Roadmap: the evidence](reference/roadmap.md) | [Roadmap](../../ROADMAP.md) | how to re-check each row of the roadmap, and what it was checked against |
| [0082: the evidence](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/decisions/0082-the-sql-adapters-keep-their-rules-in-the-database.md) | [ADR 0082](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0082-the-sql-adapters-keep-their-rules-in-the-database.md) | the survey of every rule the SQL adapters enforce in Rust, with `path:line`, the sources of the facts, and each slice's decisive cases and mutations |
| [0090: the evidence](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/decisions/0090-a-tool-result-is-bounded-when-it-is-made-and-a-command-that-succeeds-says-so.md) | [ADR 0090](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0090-a-tool-result-is-bounded-when-it-is-made-and-a-command-that-succeeds-says-so.md) | where `output` is in the code, the invariants of the success line, the tests of slice T1 |
| [0095: the evidence](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/decisions/0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md) | [ADR 0095](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0095-the-stronger-tests-check-every-adapter-against-a-model-and-run-on-main-and-fix-tests-branches.md) | what the property, concurrency, fault and budget suites build on (`path:line`), the first numbers of a budget, the third-party facts, and each slice's proof |
| [0102: the evidence](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/decisions/0102-one-image-per-class-of-binary-a-slim-agent-image-for-folder-agents.md) | [ADR 0102](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0102-one-image-per-class-of-binary-a-slim-agent-image-for-folder-agents.md) | what `adam-agent` needs at run time, the pins of the slim `agent` image, and the files and gates that hold it |
| [0101: the evidence](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/decisions/0101-only-tokio-sync-no-std-locks.md) | [ADR 0101](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0101-only-tokio-sync-no-std-locks.md) | the survey of every `std::sync` site before the change, how each kind was converted, what to check when one is added, and what the refusal in `clippy.toml` was proven against |

## Still mixed

Pages for people that still carry agent evidence, to split one at a time:

| Page | What is still in it |
|---|---|
| [`docs/reference/parity.md`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/parity.md) | the `repo:path:line` citation of every cell, the pins and *How to keep parity*; it is listed by name in `docs-check` until split |
| the crate READMEs | file citations and test lists, for people who change or embed the crate; long ones (`crates/adam-coder`, `adam-llm-agent`, `adam-assembly`) mix guide, reference and evidence |

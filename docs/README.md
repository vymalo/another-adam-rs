---
layout: home
hero:
  name: adam-rs
  text: Durable AI agents
  tagline: Every step is saved, so a dead worker loses nothing. A Rust framework with agents as Markdown folders, A2A 1.0 and three state stores.
  actions:
    - theme: brand
      text: First success
      link: /tutorials/getting-started
    - theme: alt
      text: Try the agents
      link: /tutorials/try-the-agents
    - theme: alt
      text: GitHub
      link: https://github.com/vymalo/another-adam-rs
features:
  - title: Durable by design
    details: State and every side effect are saved after each step. A worker that dies loses nothing; another resumes the run.
    link: /explanation/concepts
  - title: Agents are folders
    details: A folder with an instructions.md is an agent. adam-agent serves any folder with no build.
    link: /how-to/write-an-agent
  - title: Speaks A2A 1.0
    details: The server, the agent card and the extensions are documented method by method.
    link: /reference/a2a-server
  - title: Traits with test kits
    details: The database, the model and the code host are each a trait. Every adapter passes the same suite.
    link: /architecture/
  - title: Three state stores
    details: PostgreSQL, MongoDB or SQLite. DATABASE_URL picks one.
    link: /reference/store-adapters
  - title: Five minutes on mocks
    details: Docker Compose runs the whole stack on a scripted model, so no credential is needed.
    link: /tutorials/try-the-agents
---

# adam-rs docs

adam-rs is a Rust framework for **durable AI agents**: an agent saves its state after every step, so a worker that
dies loses nothing. Start with the [root README](../README.md), then pick the line below that matches what you want to
do. Every crate also has a `README.md` next to its `Cargo.toml`.

These pages are for people. The procedures and evidence that coding agents use live in
[`.agents/docs/`](../.agents/docs/README.md), and each page that has a counterpart there links to it
(ADR 0079).

The pages follow the four modes of [Diátaxis](https://diataxis.fr/) (ADR 0100):
tutorials teach, how-to guides finish a task, reference describes, explanation gives the reasons.

## Tutorials

| Page | When |
|---|---|
| [Get started](tutorials/getting-started.md) | you want one success in minutes: the stack up and a folder agent answering over A2A |
| [Try the agents](tutorials/try-the-agents.md) | you want to chat with the Assistant, give Adam a task and write your own agent, all on mocks, then on a real model |

## How-to guides

| Group | Page | When |
|---|---|---|
| Use | [Run it locally](how-to/run-locally.md) | you want the coder and the general agent running on your machine in minutes |
| Use | [Write an agent](how-to/write-an-agent.md) | you want an agent that is a folder of Markdown, or one with `#[tool]` functions |
| Deploy | [Deploy the coder](how-to/deploy-the-coder.md) | you are installing the image and the Helm chart on Kubernetes |
| Deploy | [Deploy and check a release](how-to/releases.md) | you want a fixed version for production: which tag to pin and how to check its signature |
| Deploy | [Back up the coder's database](how-to/back-up-the-coder-database.md) | you want the chart's own database backed up to S3, off by default |
| Operate | [Upgrade an adam deployment](how-to/upgrade-an-adam-deployment.md) | you move a running coder to a newer image: what to read, what needs your hand, what the database does |
| Operate | [The egress proxy and the network of run pods](how-to/egress-and-run-pod-network.md) | a build in a run pod cannot reach a host, or you want to let it |
| Operate | [Turn on the CPU guard of run pods](how-to/turn-on-the-cpu-guard.md) (draft) | you want to stop a run pod that burns CPU with no tool activity |
| Operate | [Read a run's state when it is stuck](how-to/read-a-stuck-run.md) | a task does not finish: is it waiting, or is it stuck, and where to look in the store |
| Operate | [Troubleshoot by error class](how-to/troubleshoot-by-error-class.md) | a pod exited or a task failed: from the class of the error to what to do |
| Operate | [Export runs for training](how-to/export-runs-for-training.md) | you want adam's runs as training records (JSON Lines in the chat shape) to fine-tune a small model for one stack, and how to curate and evaluate it |
| Operate | [Troubleshooting a local run](how-to/run-locally.md#troubleshooting), [the chart's known risks](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/deploy-the-coder.md#known-risks) | something does not work on your machine, or you want to know what can go wrong in a cluster |
| Extend | [Embed adam](how-to/embed-adam.md) | you host adam agents inside your own Rust program, a server |
| Extend | [Embed adam in an application](how-to/embed-in-an-app.md) | adam runs inside your application (a desktop or a phone), with no server and nothing on the network of its own |
| Extend | [Embed a local agent over the person's directory](how-to/embed-a-local-agent.md) | the embedded agent works over a directory of the person's, asking before each write or command |
| Extend | [Embed adam with MCP servers](how-to/embed-with-mcp-servers.md) | the embedded agents run the MCP servers the host allows |
| Extend | [Store adapters](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md#adding-a-backend) | you add a database behind the `Store` trait |

## Reference

| Group | Page | What it answers |
|---|---|---|
| API | [The A2A server](reference/a2a-server.md) | the methods, follow-ups, continuing a finished task, push notifications, `ListTasks`, the extended card and its signature, the steps, text and reasoning streams, and the A2A extensions an agent serves |
| API | [Extensions](reference/extensions.md) | every A2A extension URI an adam card can list: when it is listed, whether it is served, and its contract on the system's site |
| API | [A busy model](reference/model-busy.md) | what a run does when a model gateway answers `429` with a wait: the error, the bounded wait and what an A2A client sees |
| Configuration | [Environment variables](reference/environment.md) | every variable of the binaries, the compose stack and the tests |
| Configuration | [Agent files and `#[tool]`](reference/agent-files.md) | the folder layout and formats, validation, skills, subagents, MCP, dev reload, the macro |
| Configuration | [Hook programs (`adam-hooks/1`)](reference/hooks-protocol.md) | the JSON lines a program on stdio speaks, the points it decides, its environment and what happens when it fails |
| Configuration | [The chart](../deploy/coder/README.md) | every value of the coder's Helm chart |
| Configuration | [Dashboards](../deploy/dashboards/README.md) | the Grafana dashboards of the exported metrics: what each panel shows, how they are generated and checked, and what a deployment needs to import them |
| Configuration | [Release artifacts](reference/release-artifacts.md) | the image, chart, binaries and notes of a release, and their names |
| Configuration | Parity of the surfaces | every setting and feature by surface (coder, folder agent, embedded engine, orchestrator, platform), and the gaps |
| Errors | [Errors](reference/errors.md) | error classes, the variant-to-class tree, A2A codes and exit codes |
| Mixed batches | [Mixed batches](reference/mixed-batches.md) | what a gateway checks of an upload that carries several runs' batch lines |
| Chained responses | [Chained responses](reference/chained-responses.md) | what a Responses request sends, how it recovers when the provider forgot a response, and what it saves |
| Message parts | [Message parts](reference/message-parts.md) | how a data part, a file and a `Say` of parts reach the model, and which model clients can send a file |
| Rust API | [Rustdoc of the library crates](rust/adam/index.html){target="_self"} | the generated API of every library crate (published with the site); [the crate map](architecture/05-building-block-view.md#the-crate-map) says which crate does what, and each crate's README is its guide |
| Behaviour | [The coder agent](reference/coder-agent.md) | its flow and states, the rules its tools enforce, how a run ends |
| Behaviour | [Child runs and remote tasks](reference/child-runs.md) | how a subagent waits, and every failure interleaving |
| Behaviour | [Workspace and environments](reference/workspace-and-environments.md) | placement, a run's slots, devcontainers and run pods |
| Behaviour | [Store adapters](reference/store-adapters.md) | what each database adapter guarantees and how, data caveats |
| Local stack | [The local stack](reference/dev-stack.md) | compose services, mocks, scripted models |
| Terms | [Glossary](architecture/12-glossary.md) | each term in one line, with its ADR |
| Status | [Roadmap](../ROADMAP.md) | what the library has built and what it has not |
| Layout | [Repository layout](reference/repository-layout.md) | what each folder of the repository holds |

## Explanation

| Page | What it answers |
|---|---|
| [Concepts](explanation/concepts.md) | the ideas in one screen: run, journal, lease, store, host role, agent folder, tool, A2A server |
| [How a release happens](explanation/how-a-release-happens.md) | how a merge becomes a signed image, chart and binary |
| [Architecture](architecture/README.md) | the mental model, the crate map, the ports, the path of a task, the run lifecycle, the data schema, signals, errors (it mixes explanation and reference; ADR 0100 says why it stays one page) |

## Decisions

Decisions: every ADR, with its decision in one line. ADRs are history: a change to a past
decision is a dated *Amended* note, never a silent edit.

## Plans and reviews

| Page | What it is |
|---|---|
| [Roadmap](../ROADMAP.md) | the library's roadmap; it names the other repositories' roadmaps |
| Optimisation review, 2026-11-18 | where the framework's RAM, CPU and I/O go, and the ranked fixes |

## Contributing

| Page | When |
|---|---|
| [Contributing](../CONTRIBUTING.md) | you want to pick an issue, build, test and open a pull request |
| [Contribute](how-to/contribute.md) | you want the way through the contributing pages |
| [Install the adam skills](how-to/install-the-adam-skills.md) | you want the skills this repository provides in your repository |
| [Testing](how-to/testing.md) | you want to run or add tests, the end-to-end scripts, or check the chart |
| [Security](../SECURITY.md) | you found a vulnerability: report it privately |
| [The benchmark harness](../bench/README.md) | you want to compare adam-coder and OpenCode on real tasks, with a hard cap on spend |

## Writing these docs

* One mode per page: tutorial, how-to guide, reference or explanation. Text of another mode moves to a page of that
  mode and a link replaces it.
* Short pages, the answer first: tables and diagrams over prose, a link instead of a copy.
* A process gets a Mermaid pair: a `sequenceDiagram` for the interaction and a `stateDiagram-v2` for the lifecycle.
* A change that alters behaviour updates its page in the same pull request.
* Facts about third parties are marked *verified* (date and source) or *unverified*.
* Evidence, procedures and checks go on the agent page of the same path, not here.

Which page a change updates, and how the docs are checked: [write these docs](how-to/write-these-docs.md).

<h1 align="center">
<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/public/brand/hero-narrow-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/public/brand/hero-narrow-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/brand/hero-dark.svg">
  <img alt="adam-rs. Durable AI agents. Every step is saved, so a dead worker loses nothing. A2A 1.0, 67 crates, 3 durable stores, Rust 1.98 minimum." src="docs/public/brand/hero-light.svg" width="100%">
</picture>
</h1>

adam-rs is a Rust framework for **durable AI agents**. An agent is a state machine whose state and every side
effect are saved after each step, so a worker that dies loses nothing and another resumes the run. Agents are
written as **Markdown folders** (plus `#[tool]` functions when you need code), speak **A2A 1.0**, and run on any
OpenAI-compatible model. Every piece of infrastructure (database, model, code host) is a trait with a test kit.

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/public/brand/strip-narrow-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/public/brand/strip-narrow-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/brand/strip-dark.svg">
  <img alt="adam-rs by the numbers: 2 binaries, 2 container images, 3 host roles, 1 file to start an agent." src="docs/public/brand/strip-light.svg" width="100%">
</picture>

<details>
<summary>How these numbers were counted</summary>

They are read from the repository, so they can drift. Count again with these commands.

- **67 crates:** `ls crates | wc -l`. The two binaries are in `bin/` and are not counted here.
- **3 durable stores:** the `adam-store-*` crates, less `adam-store-testkit` (PostgreSQL, MongoDB, SQLite).
- **2 binaries:** `ls bin | wc -l` (`adam-agent` and `adam-egress`).
- **2 container images:** the table below (`agent` and `coder`).
- **3 host roles:** the `Role` enum of [`adam-host`](crates/adam-host/README.md) (`all`, `control-plane`, `worker`).
- **1 file to start an agent:** `agent/instructions.md`, as [the smallest agent](docs/how-to/write-an-agent.md#the-smallest-agent) says.
- **Rust 1.98:** `rust-version` in the root `Cargo.toml`.

</details>

## What is in the box

| | What it is | Try it |
|---|---|---|
| **Assistant** | a chat-only agent: answers in plain words and asks when it needs to know more. It is [`adam-agent`](bin/adam-agent/README.md) serving the folder [`dev/agents/assistant`](dev/agents/assistant/agent/instructions.md) | `dev/chat.sh` |
| **Adam** (the `coder` profile of [`adam-agent`](crates/adam-coder/README.md)) | a general agent that also takes a coding task to a checked pull request: worktree, edits, the project's own checks, push, pull request | `dev/chat.sh http://127.0.0.1:8080` |
| **Your agent** | [`adam-agent`](bin/adam-agent/README.md) serves **any** agent folder (instructions, skills, subagents, MCP tools) with no build; the Painter in [`dev/agents/painter`](dev/agents/painter/agent/instructions.md) is one with tools | [write an agent](docs/how-to/write-an-agent.md) |
| [`adam-egress`](bin/adam-egress/README.md) | an HTTPS-only forward proxy with an allow-list, for the sandboxes that run an agent's commands | its README |
| The library | [`crates/`](docs/architecture/05-building-block-view.md#the-crate-map): host adam agents in your own Rust program | [embed adam](docs/how-to/embed-adam.md) |

Two images, one per class of binary (ADR 0102):

| Image | For | What is in it |
|---|---|---|
| `ghcr.io/vymalo/another-adam-rs/agent` | an agent that is only a folder | `adam-agent` and `tini` on distroless: tens of megabytes, no shell, no toolchain, no git ([docker/agent](docker/agent/README.md)) |
| `ghcr.io/vymalo/another-adam-rs/coder` | the coder and its run pods | every binary, on the workspace image (Rust, Flutter, Node, git, language servers); it still carries `adam-agent` |

## Install `adam-agent`

`adam-agent` is one binary that serves an agent folder over A2A. On macOS or Linux (arm64 or x86_64):

```sh
brew install vymalo/tap/adam-agent
adam-agent --version
```

It needs, to run on a laptop: **an agent folder** (a directory with `agent/instructions.md`, nothing else is
required: [the smallest agent](docs/how-to/write-an-agent.md#the-smallest-agent)), **an OpenAI-compatible model
endpoint** with its key, and **a bearer token** your client will present. No database server: `DATABASE_URL=sqlite://<file>`
keeps the runs in one file. Nothing else is read from disk, and nothing is installed beside the binary.

```sh
mkdir -p my-agent/agent && printf -- '---\nname: chat\ndescription: A chat assistant.\n---\nYou are a helpful assistant.\n' > my-agent/agent/instructions.md
ADAM_AGENT_DIR=my-agent DATABASE_URL="sqlite://$PWD/adam.db" MODEL_BASE_URL=https://your-gateway.example/v1 MODEL=your-model MODEL_API_KEY=... \
  A2A_BEARER_TOKENS=dev-token PUBLIC_URL=http://127.0.0.1:8080/ adam-agent    # the card: curl http://127.0.0.1:8080/.well-known/agent-card.json
```

Every variable: [`adam-agent`'s README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-agent/README.md#configuration). The archives, their signed checksums and
how to verify them are on each [GitHub release](https://github.com/vymalo/another-adam-rs/releases) and in
[Deploy and check a release](docs/how-to/releases.md#check-an-adam-agent-archive). The macOS binaries are not notarized.

## Try it in five minutes

You need Docker with Compose v2, `curl` and `jq`. The stack runs on mocks (a scripted model, a fake GitHub, a
local git server), so no credential is needed. The first build takes several minutes.

```sh
docker compose --profile app up -d --build --wait
dev/chat.sh                                  # chat with the Assistant (:8084)
dev/chat.sh http://127.0.0.1:8080            # Adam, the coder; try:
# In http://git-server:8080/local/sandbox.git (base branch main), add hello.txt containing hello.
docker compose --profile app down -v         # stop and forget everything
```

On the mocks the model is scripted, so the answers are canned. **For a real conversation**, point the stack at any
OpenAI-compatible endpoint; the key stays in your shell:

```sh
export MODEL_BASE_URL=https://your-gateway.example/v1 MODEL=your-model MODEL_API_KEY=...
docker compose -f compose.yaml -f dev/compose.real-model.yaml --profile app up -d --wait
```

Adam still works on the local git server and the mock GitHub, so nothing but the model calls leaves your machine.
The whole walk-through, the Painter and your own agent included: **[Try the agents](docs/tutorials/try-the-agents.md)**.

## Make your own agent

An agent is a folder with an `instructions.md`: a YAML header (name, limits, the card other agents read) and the
instructions in Markdown. Copy the Assistant, change the words, restart:

```sh
cp -R dev/agents/assistant/agent /tmp/my-agent && chmod -R a+rX /tmp/my-agent
AGENT_FOLDER=/tmp/my-agent docker compose --profile app up -d --wait agent
```

Add `skills/`, `subagents/`, `commands/` or an `mcp.json` for tools: [the agent files](docs/reference/agent-files.md).

## How it works

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/public/brand/arch-narrow-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/public/brand/arch-narrow-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/brand/arch-dark.svg">
  <img alt="Figure 1. Architecture. Clients speak A2A to the control plane (adam-a2a and adam-a2a-runtime). The runtime claims a run, journals each step and commits with a version check. Agents are folders or Rust. Four ports sit below: store, model, notifier and code host." src="docs/public/brand/arch-light.svg" width="100%">
</picture>

*Fig. 1. One server speaks A2A. The runtime saves every step. Each port is a trait with a test kit.*

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/public/brand/flow-narrow-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/public/brand/flow-narrow-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/brand/flow-dark.svg">
  <img alt="Figure 2. A run that survives a dead worker. A client opens a run. Worker A claims it and commits step 1, then dies in step 2. The lease expires. Worker B claims the run, finds step 1 in the journal and does not run it again, then commits step 2 and finishes. The client gets the events." src="docs/public/brand/flow-light.svg" width="100%">
</picture>

*Fig. 2. The lease only avoids wasted work. The version check on every commit is what keeps the state correct ([concepts](docs/explanation/concepts.md)).*

<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/public/brand/matrix-narrow-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/public/brand/matrix-narrow-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/brand/matrix-dark.svg">
  <img alt="Table 1. Three state stores side by side. PostgreSQL and MongoDB need a database server; SQLite keeps everything in one file. Only PostgreSQL wakes other processes live, and only PostgreSQL and MongoDB let the control plane and the workers run apart. All three pass the same conformance suite." src="docs/public/brand/matrix-light.svg" width="100%">
</picture>

*Table 1. From [the environment reference](docs/reference/environment.md): `DATABASE_URL` picks the store.*

- [Architecture](docs/architecture/README.md): the arc42 sections, from the context to the glossary.
- [Concepts](docs/explanation/concepts.md): the ideas behind the terms.

## API catalogue

The A2A server serves a public API catalogue at `/.well-known/api-catalog`, as [RFC 9727](https://www.rfc-editor.org/rfc/rfc9727.html)
defines it. It is a Linkset (`application/linkset+json; profile="https://www.rfc-editor.org/info/rfc9727"`, arrays as in
[RFC 9264](https://www.rfc-editor.org/rfc/rfc9264.html)). It lists the A2A endpoint, its agent card and its health route, and it needs
no credential. The optional key `a2a.catalog` sets what it lists. See [the reference](docs/reference/api-catalog.md).

## Documentation

| | |
|---|---|
| [`docs/`](docs/README.md) | the index, by what you want to do |
| Get started | [try the agents](docs/tutorials/try-the-agents.md), [run locally](docs/how-to/run-locally.md) |
| Guides | [write an agent](docs/how-to/write-an-agent.md), [deploy the coder](docs/how-to/deploy-the-coder.md), [embed adam](docs/how-to/embed-adam.md), [embed in an application](docs/how-to/embed-in-an-app.md) |
| Reference | [the A2A server](docs/reference/a2a-server.md), [environment variables](docs/reference/environment.md), [agent files](docs/reference/agent-files.md), [errors](docs/reference/errors.md), [the local stack](docs/reference/dev-stack.md) |
| [Architecture](docs/architecture/README.md) | how it works inside |
| Decisions | ADRs: why it is the way it is |
| [Benchmark](bench/README.md) | the coder against OpenCode on the same tasks and model |

## Roadmap and contributing

- **Roadmap:** the library's own roadmap, with what is missing, incomplete and long, is [`ROADMAP.md`](ROADMAP.md).
- **Contributing:** [`CONTRIBUTING.md`](CONTRIBUTING.md). Work on a branch and open a pull request against `main`;
  commits are Conventional Commits; the checks CI runs are in [Testing](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/testing.md#the-commands-ci-runs).
  Update the matching guide, reference or crate README in the same change as any change to behaviour.
- **Security:** report a vulnerability privately, as [`SECURITY.md`](SECURITY.md) says.
- **AI assistants:** `docs/` is written for people. A coding agent starts at [`CLAUDE.md`](CLAUDE.md) (`AGENTS.md`
  links to it) and finds its procedures and evidence in [`.agents/docs/`](.agents/docs/README.md). Repositories that
  integrate adam-rs install its skills with `npx skills add vymalo/another-adam-rs --list`.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT) at your
option. Vendored agent skills keep their own licenses; see [third-party-notices.md](third-party-notices.md).

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in this work by
you, as defined in the Apache-2.0 license, shall be dual licensed as above, without any additional terms or
conditions.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/README.md):

- [Features](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/README.md#features)

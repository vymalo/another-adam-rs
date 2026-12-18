# Building block view

The building blocks are the crates: `crates/*` and `bin/*`. A new crate joins by adding a directory with a `README.md`.

## The crate map

![Core chain of crates, from adam-core up to the binaries. An arrow means depends on.](img/crate-map.svg)

An arrow means "depends on"; the dashed one is an optional Cargo feature. The service enables all three stores by default. The figure leaves out `adam-error` and `adam-cell`, which most crates use, and the test kits. Each kit runs the conformance suite of its port ([testing](../how-to/testing/adding-a-backend.md)): `adam-store-testkit`, `-notify-`, `-model-`, `-mcp-`, `-code-tools-`, `-export-`, `-admission-`, `-confine-`, `-device-state-`, `-memory-`, `-plugin-`, `-session-link-testkit`, and `adam-agent-fixture`.

## The pages

| Page | Crates |
|---|---|
| [The core](05a-core.md) | error, cell, core, model, runtime, llm-agent, a2a, service, host |
| [Adapters](05b-adapters.md) | stores, model wires, workspace, agent folder |
| [Governance and support](05c-governance-and-support.md) | budget, config, telemetry, plugins, memory, export |
| [Processes, roles and profiles](05d-processes-and-profiles.md) | what `serve` builds, `ROLE`, profiles |

Every crate has a `README.md` with its API, variables and tests ([layout](../reference/repository-layout.md)).

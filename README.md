<h1 align="center">
<picture>
  <source media="(max-width: 600px) and (prefers-color-scheme: dark)" srcset="docs/public/brand/hero-narrow-dark.svg">
  <source media="(max-width: 600px)" srcset="docs/public/brand/hero-narrow-light.svg">
  <source media="(prefers-color-scheme: dark)" srcset="docs/public/brand/hero-dark.svg">
  <img alt="adam-rs. Durable AI agents. Every step is saved, so a dead worker loses nothing. A2A 1.0, 67 crates, 3 durable stores, Rust 1.98 minimum." src="docs/public/brand/hero-light.svg" width="100%">
</picture>
</h1>

adam-rs is a Rust framework for **durable AI agents**. Every step is saved, so a dead worker loses nothing and another resumes the run. Agents are **Markdown folders**, speak **A2A 1.0** and use any OpenAI-compatible model.

```sh
brew install vymalo/tap/adam-agent
```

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

*Fig. 2. The lease avoids wasted work. The version check on every commit keeps the state correct.*

## Read on

- [Install](docs/overview/install.md) and [try it in five minutes](docs/overview/try-it.md)
- [Make your own agent](docs/overview/make-an-agent.md), [what is in the box](docs/overview/whats-in-the-box.md)
- [Docs index](docs/README.md), [architecture](docs/architecture/README.md), [API catalogue](docs/overview/api-catalogue.md)
- [Concepts](docs/explanation/concepts.md), [the numbers](docs/overview/numbers.md), [the project](docs/overview/project.md): roadmap, security, license

Licensed under Apache-2.0 or MIT, at your option: [LICENSE-APACHE](LICENSE-APACHE), [LICENSE-MIT](LICENSE-MIT).

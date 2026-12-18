---
name: aa-hexagonal
description: Ports and adapters for Rust, TypeScript, Kotlin and Swift - one port per kind of work, a facade over a cache, a CPU and an optional GPU adapter, a builder that detects the machine, conformance testkits, and the three lanes that keep a screen at 60 fps. Load before you add or change a port, an adapter, a composition root, a worker pool, a UI page or a mobile plugin, or when you move old code into this shape.
license: Apache-2.0
---

# Ports, facades and lanes

The domain knows nothing outside itself. Ports say what it needs. Adapters do the I/O. One
composition root per binary picks the adapters.

## The shape

Each kind of work is a port. A facade implements the port and delegates; it holds no rule.

```
Render -> RenderPdf -> RenderPdfFacade -> RenderPdfCacheable
                                       -> RenderPdfCpu
                                       -> RenderPdfGpu (optional)
```

The facade asks the cache, then picks the GPU when it is present and fits, else the CPU, then
stores the result.

The builder sits beside the facade; only the root calls it. It probes the machine and adds
the GPU adapter when the probe passes. A cargo feature, a generic or a closed enum picks an
adapter, never a runtime registry. Callers hold the port. A new kind of work adds a port and
adapters; callers never change.

## The rules

Twenty rules (F1 to F5, 1 to 15), each with its check: [rules](references/rules.md) and
[checks](references/checks.md). A repository's own AGENTS.md rules come first.

## The patterns

| You write | Read |
|---|---|
| A port, a facade, adapters, a builder (Rust) | [rust](references/rust.md) |
| The suite every adapter of a port runs | [testkit](references/testkit.md) |
| A UI page | [typescript](references/typescript.md) |
| An Android or iOS plugin | [kotlin-swift](references/kotlin-swift.md) |
| Work a screen waits on | [lanes](references/lanes.md) |
| A move of old code into this shape | [migrate](references/migrate.md) |

## The crate graph

Each crate names its ring:

```toml
[package.metadata.hexagonal]
ring = "domain" # or ports, usecase, adapter, root
```

[rings.mjs](scripts/rings.mjs) fails when a crate reaches a ring it may not, or names none:

```sh
cargo metadata --format-version 1 | node <skill-dir>/scripts/rings.mjs
```

## Rules for agents

1. Write the failing test first: the testkit for a port, a check for a rule.
2. A rule belongs to the domain, never to an adapter or a facade.
3. Never add an `#[allow]` for a lint these rules use without a reason on the same line.
4. A new port, port signature or runtime dependency is hard to reverse: write a proposed
   ADR (`aa-madr`).
5. Spans stay local. No timer sends them anywhere.

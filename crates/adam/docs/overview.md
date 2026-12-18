# Overview

```toml
[dependencies]
adam = "0.1"
```

| Feature | Default | What |
|---|---|---|
| `macros` | yes | `#[tool]` (`adam::tool`, and in the prelude) |
| `remote` | yes | remote subagents (`a2a:` in a subagent file): the A2A client, an HTTP client and TLS (turns on `adam-assembly/remote`; see [Without remote subagents](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md#without-remote-subagents-feature-remote)). An application that embeds adam (ADR 0047) turns it off with `default-features = false`, and `bind` then refuses an `a2a:` subagent with `Error::RemoteNotEnabled`. This crate depends on `adam-assembly` without its defaults, so a crate that turns `adam`'s off gets no `remote` |
| `a2a` | no | `Assembly::card`: the root agent's `card:` as an `adam_a2a::AgentCardConfig` (turns on `adam-assembly/a2a`, and with it `adam-assembly/remote`) |

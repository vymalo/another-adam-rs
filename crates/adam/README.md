# adam

The facade of adam-rs: one dependency for writing an agent. It re-exports
[`adam-llm-agent`](../adam-llm-agent/README.md) (with its `schema` feature), the `#[tool]` macro of
[`adam-macros`](../adam-macros/README.md), and the model, runtime, core and error crates as modules
(`adam::model`, `adam::runtime`, `adam::core`, `adam::error`), [`adam-agent-fs`](../adam-agent-fs/README.md)
as `adam::agent_fs`, [`adam-assembly`](../adam-assembly/README.md) as `adam::assembly`, and it adds a
`prelude` and the `include_agent!` macro.

## Parts

- [Overview](docs/overview.md), [more](docs/overview-3.md), [more](docs/overview-4.md)
- [`#[tool]`](docs/tool.md), [more](docs/tool-2.md), [more](docs/tool-3.md), [more](docs/tool-4.md), [more](docs/tool-5.md), [more](docs/tool-6.md), [more](docs/tool-7.md), [more](docs/tool-8.md), [more](docs/tool-9.md), [more](docs/tool-10.md), [more](docs/tool-11.md)
- [Tests](docs/tests.md), [more](docs/tests-2.md)

Sections that left this page earlier are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-assembly/README.md).

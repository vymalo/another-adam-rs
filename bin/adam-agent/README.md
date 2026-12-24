# adam-agent

One binary that serves any agent folder over A2A. The agent is files read at start: instructions, card, skills, subagents and the MCP servers it uses. A chat assistant or a researcher is a folder, not a build.

```sh
ADAM_AGENT_DIR=dev/agents/assistant \
DATABASE_URL=postgres://postgres:postgres@127.0.0.1:5432/adam_test \
MODEL_BASE_URL=http://127.0.0.1:8081/v1 MODEL_API_KEY= MODEL=mock-assistant \
A2A_BEARER_TOKENS=dev-token PUBLIC_URL=http://127.0.0.1:8080/ \
  cargo run -p adam-agent
```

Homebrew: `brew install vymalo/tap/adam-agent`. `--version` and `--help` answer before configuration is read. Any other run is configured by its environment alone; none is exit 78. A laptop needs the folder, a model endpoint, a bearer token, `PUBLIC_URL` and `DATABASE_URL=sqlite://<file>`: [quick start](../../docs/overview/install.md).

It sits on [`adam-service`](../../crates/adam-service/README.md). Two [profiles](docs/profiles.md) share one process.

- [Profiles](docs/profiles.md) and [access tiers](docs/access-tiers.md)
- [Tools that wait for a yes](docs/approval-tools.md) (`APPROVAL_TOOLS`)
- [MCP servers from the folder](docs/mcp-servers.md) and [their startup](docs/mcp-startup.md)
- [Rules for MCP servers](docs/mcp-rules.md)
- [Files from a server](docs/mcp-files.md) and [large uploads](docs/uploads.md)
- [Signing](docs/signing.md)
- The card says where the agent's commands run: [`none` or `local`](../../crates/adam-a2a/docs/sandbox-declaration.md)
- [The process and its exit codes](docs/process.md)
- Pools: a worker builds one `LocalAdmission` from `MAX_MODEL_CALLS`, `MAX_TOOL_CALLS_IN_FLIGHT` and the other ceilings, gives it to the agent (`WorkerParts::admission`) and reports it as `resources/v1` (ADR 0117)

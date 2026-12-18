# The local stack: mocks

| Service | Host address | What it is |
|---|---|---|
| `mock-openai` | `http://127.0.0.1:8081/v1` | WireMock: the Responses API (`POST /v1/responses`, also without `/v1`), text and tool-call answers streamed or not, `/v1/models`, and for `MODEL_WIRE=anthropic` a canned text answer at `/v1/messages` and `/anthropic/v1/messages` (ADR 0097). Chat Completions only for the scripted turns of `dev/live-probe.sh` (`probe.json`). Scripted models: `mock-coder`, `mock-assistant`, `mock-researcher`, `mock-painter` ([scripts](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/dev-stack.md#scripted-models)) |
| `mock-github` | `http://127.0.0.1:8082` | WireMock: the GitHub REST subset `adam-code-host-github` uses (list and open pull requests, create a repository, the owner's kind, the login) and the App token trade (`POST /app/installations/{id}/access_tokens`, a token that lasts four minutes) |
| `mock-github-mcp` | `http://127.0.0.1:8085/mcp` | WireMock: the GitHub MCP streamable HTTP endpoint, [described here](mock-github-mcp.md) |
| `mock-image-mcp` | `http://127.0.0.1:8086/mcp` | WireMock: an image MCP server for the painter agent, no authentication: `initialize` with `instructions`, `tools/list`, `tools/call` of `draw` (one `image` block, a 1x1 PNG), `prompts/list`, `prompts/get` of `scene` |
| `git-server` | `http://127.0.0.1:8083/local/sandbox.git` | bare repositories over smart HTTP (nginx + git-http-backend), seeded from `dev/git-server/seed/<owner>/<name>/`, no authentication |

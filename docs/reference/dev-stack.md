# The local stack: services, mocks and scripted models

`compose.yaml` starts the databases, WireMock stand-ins for the external systems, a local git remote and,
under the `app` profile, the coder and a general agent wired to all of them. Ports bind to `127.0.0.1` and
every credential in the file is a dummy. To run it, see [Run it locally](../how-to/run-locally.md); to run
the end-to-end scripts, [Testing](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/testing.md#end-to-end-scenarios).

```mermaid
flowchart LR
    subgraph host["Host"]
        cargo["cargo test<br/>ADAM_TEST_* variables"]
        curl["curl, an A2A client"]
    end

    subgraph stack["Compose project adam-rs"]
        pgs[("postgres :5432<br/>database adam_test")]
        mongos[("mongodb :27017<br/>standalone")]
        reds[("redis :6379<br/>AOF, no eviction")]
        moai["mock-openai :8081<br/>WireMock, Responses"]
        mogh["mock-github :8082<br/>WireMock, pull requests, GitHub App token trade"]
        gitsrv["git-server :8083<br/>nginx + git-http-backend<br/>local/sandbox.git"]
        cdr["coder :8080<br/>profile app, built from docker/coder/Dockerfile"]
        agentdir[/"crates/adam-coder/agent<br/>mounted read-only at /etc/adam/agent"/]
        gen["agent :8084<br/>profile app, the same image, entrypoint adam-agent"]
        genagentdir[/"dev/agents/assistant/agent<br/>mounted read-only at /etc/adam/agent"/]
    end

    curl -->|"A2A, bearer dev-token"| cdr
    cdr -->|"DATABASE_URL"| pgs
    cdr -->|"MODEL_BASE_URL"| moai
    cdr -->|"GITHUB_API_URL"| mogh
    cdr -->|"repository in the task"| gitsrv
    agentdir -->|"ADAM_AGENT_DIR, read at startup"| cdr
    curl -->|"A2A, bearer dev-token"| gen
    gen -->|"DATABASE_URL, runs scoped by agent name"| pgs
    gen -->|"MODEL_BASE_URL, model mock-assistant"| moai
    genagentdir -->|"ADAM_AGENT_DIR, read at startup"| gen

    cargo --> pgs
    cargo --> mongos
    cargo --> reds
    cargo --> moai
    cargo --> mogh
```

## Services

| Service | Host address | What it is |
|---|---|---|
| `postgres` | `127.0.0.1:5432` | PostgreSQL 18.7 (the store's floor, pinned by tag and digest), database `adam_test`, user and password `postgres`; its volume is `postgres-18-data` (a PostgreSQL 16 volume of an earlier stack is not upgraded: remove it when done) |
| `mongodb` | `127.0.0.1:27017` | MongoDB 8.0 (the newest of CI's two), standalone; used by the store tests and the L2 memory suite (`adam-store-mongodb`, feature `memory`) |
| `redis` | `127.0.0.1:6379` | Redis 8.2 (pinned by tag and digest), AOF on (`appendfsync everysec`), `maxmemory-policy noeviction`: the durability a lesson store needs and a deployment's choice to make ([`adam-memory-redis`](../../crates/adam-memory-redis/README.md)); used by the L2 memory suite only |
| `toxiproxy` (profile `faults`) | `http://127.0.0.1:8474` (API), proxies on `15432` (PostgreSQL) and `17017` (MongoDB) | toxiproxy 2.13.0 (pinned by tag and digest, *verified 2026-12-03*): the stronger tests' wire faults ([testing](../how-to/testing.md#faults-on-the-wire-and-kills)); the tests make the proxies over the API, forwarding to `postgres:5432` and `mongodb:27017` |
| `mock-openai` | `http://127.0.0.1:8081/v1` | WireMock: the Responses API (`POST /v1/responses`, also without `/v1`; a canned text answer, complete and streamed, for `MODEL_WIRE=anthropic` at `POST /v1/messages` and `/anthropic/v1/messages`; the wire adam speaks by default, [ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md)), text and tool-call answers, streamed or not, and `/v1/models`; it speaks Chat Completions only for the scripted turns of `dev/live-probe.sh` (`probe.json`), so an agent against it otherwise runs on the default wire; the models `mock-coder`, `mock-assistant`, `mock-researcher` and `mock-painter` are scripted ([below](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/dev-stack.md#scripted-models)) |
| `mock-github` | `http://127.0.0.1:8082` | WireMock: the GitHub REST subset `adam-code-host-github` uses (list and open pull requests, create a repository, the owner's kind, the login) and the GitHub App token trade (`POST /app/installations/{id}/access_tokens`, a token that lasts four minutes) |
| `mock-github-mcp` | `http://127.0.0.1:8085/mcp` | WireMock: the GitHub MCP server's streamable HTTP endpoint (behind a bearer, `401` without; `initialize`, `tools/list` with the twelve read tools, `tools/call` of `get_me` and `list_branches`; any other tool is an error result "not scripted") |
| `mock-image-mcp` | `http://127.0.0.1:8086/mcp` | WireMock: an image MCP server's streamable HTTP endpoint for the painter agent (no authentication; `initialize` with `instructions`, `tools/list` and `tools/call` of `draw` (one `image` block, a 1x1 PNG), `prompts/list` and `prompts/get` of `scene`) |
| `git-server` | `http://127.0.0.1:8083/local/sandbox.git` | bare repositories over smart HTTP (nginx + git-http-backend), seeded from `dev/git-server/seed/<owner>/<name>/`, no authentication |
| `coder` (profile `app`) | `http://127.0.0.1:8080/` | the coder built from `docker/coder/Dockerfile`, bearer token `dev-token`; its folder `crates/adam-coder/agent` is mounted read-only at `/etc/adam/agent` |
| `github-mcp` (profile `app`) | none (the coder's network) | the real GitHub MCP server (`github-mcp-server http --read-only`), the coder's sidecar with no credential; idle here, the coder reads `mock-github-mcp` |
| `agent` (profile `app`) | `http://127.0.0.1:8084/` | `adam-agent` from the **coder's image** (entrypoint `tini -- adam-agent`), token `dev-token`, serving `dev/agents/assistant/agent`, model `mock-assistant`; shares the coder's database (runs are scoped by agent name). Its model is profiled by [`dev/agents/assistant/model-aliases.json`](../../dev/agents/assistant/model-aliases.json) with the four reasoning levels `none`, `low`, `medium` and `high` over the `reasoning_effort` wire, so its card lists `reasoning/v1` and `dev/gateway-usage-check.sh` can pick one |

The coder waits for `postgres`, `mock-openai`, `mock-github` and `git-server`. Its `mcp.json` in this stack is
`dev/coder-agent/mcp.json`, mounted over the folder's, with `GITHUB_MCP_URL=http://mock-github-mcp:8080` and
`MCP_ALLOW_INSECURE=true` (plain `http` to another container; development only). `CREATE_REPO_OWNERS` is
`scratch`. The coder authenticates with a dummy token unless `-f dev/compose.github-app.yaml` is added (below).
Ports move with variables ([Environment](environment/07-the-egress-proxy-git-sandbox-and-local-stack.md#local-stack-composeyaml)). Set `ADAM_BUILD_REVISION` in `.env` to see a
revision on the cards (`0.1.0+<sha7>`); unset, they say `unknown`.

## Measuring a run's writes

`dev/p2-measure.sh` runs the transcript measurement `counting::measure_transcript_write` (one run,
50 commits, each appending a 10 KB message) against the stack and prints, per store, the `pg_relation_size` and
`pg_total_relation_size` of the run and journal tables, the `pg_stat_wal` delta (PostgreSQL 14+), the
`collStats` sizes and the WiredTiger block-manager and log deltas. It is run by hand — before and after the P2
slices — and skips a store whose `ADAM_TEST_POSTGRES_URL` or `ADAM_TEST_MONGODB_URI` is unset, so it does
nothing on a machine without the databases. Use a fresh database for absolute sizes. See
[Testing](../how-to/testing.md#other-checks).

## Overrides

| File | What it adds |
|---|---|
| `dev/compose.github-app.yaml` | the coder as a **GitHub App**: an init service makes a throwaway RSA key into a volume (none is committed), `GITHUB_TOKEN` is off, the coder gets `GITHUB_APP_ID`, `GITHUB_APP_OWNERS` (`local,scratch,other-org`, no pin) and `GITHUB_APP_PRIVATE_KEY_PATH`, and `ALLOW_COMMANDS_NEXT_TO_SECRETS=true`, because the stack runs the commands in the coder's own container beside a key file, which the coder refuses (exit 78) otherwise. It finds each owner's installation at `mock-github` (every owner on installation 67890, `other-org` on 67891), trades its JWT and uses the installation token for `git`, REST and MCP calls. WireMock cannot check an RS256 signature; that is `cargo test -p adam-workspace --test github_app`. |
| `dev/compose.real-model.yaml` | the `agent` and the `coder` on a **real model**: `MODEL_BASE_URL` and `MODEL` come from your shell (required, the stack refuses to start without them), with either `MODEL_API_KEY` or `MODEL_AUTH=device` and `MODEL_OAUTH_ISSUER`, `MODEL_OAUTH_CLIENT_ID` (each service then signs in on its own: its code is in its log); `DEFAULT_MODEL_CONTEXT_WINDOW` defaults to `131072`. Nothing else changes: the coder still uses `mock-github`, `mock-github-mcp` and `git-server`, the painter `mock-image-mcp`. The key is never in a file; `docker compose config` prints it, so do not paste that output. [Try the agents](../tutorials/try-the-agents.md#6-on-a-real-model) |

There is no override that gives a run an environment of its own: here the coder's commands run in its
own container. A repository's own environment is a run pod of the image its `devcontainer.json` names,
on Kubernetes ([ADR 0052](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0052-no-podman-a-repositorys-own-environment-is-a-run-pod-of-its-image.md)).

## `mock-openai` scenarios

Selected by the request header `X-Mock-Scenario: <name>`, or by `[mock:<name>]` anywhere in the request body.
Mappings: `dev/wiremock/mock-openai/`.

| Scenario | Answer |
|---|---|
| (none) | a text answer; with `"stream": true` an SSE stream: role chunk, text chunks, finish chunk, a usage chunk (empty `choices`), `data: [DONE]` |
| `tool-call` | a call of the **first tool the request declares** with arguments `{}` (`finish_reason: tool_calls`), streamed or not. Once the history holds a `tool` message the mock answers in text instead, so an agent loop ends |
| `rate-limit` | `429` with `Retry-After: 2` |
| `server-error` | `500` |
| `unauthorized` | `401` `invalid_api_key` |
| `context-length` | `400` `context_length_exceeded` |

These apply to every model except `mock-coder` and `mock-assistant`, which follow their scripts.
The error scenarios apply to streaming and non-streaming requests alike and persist as long as the header or
keyword is sent.

## `mock-github-mcp`

Production runs the real server as a sidecar of the coder's pod; the stack has no GitHub to give it, so the mock
stands in over the same transport. It answers JSON with no session id and no standalone stream (`GET` and
`DELETE` are `405`), which `rmcp`, the client of `adam-mcp`, accepts (*verified* by
`cargo test -p adam-mcp --test wiremock_compose`, which CI runs). `get_me` is `{"login":"dev-user"}`,
`list_branches` is `[{"name":"main"}]`. The dev `mcp.json` holds no credential: the coder sends the credentials of
each call and a placeholder (`ghs_adam_listing_only`) to list the tools at startup. `dev/coder-e2e.sh` reads the
mock's journal.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/dev-stack.md):

- [`mock-github` scenarios](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/dev-stack.md#mock-github-scenarios)
- [`mock-image-mcp`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/dev-stack.md#mock-image-mcp)
- [`mock-uploads`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/dev-stack.md#mock-uploads)
- [`git-server`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/dev-stack.md#git-server)
- [Scripted models](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/dev-stack.md#scripted-models)

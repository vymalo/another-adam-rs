# The local stack: services, mocks and scripted models

`compose.yaml` starts the databases, WireMock stand-ins for the external systems, a local git remote and,
under the `app` profile, the coder and a general agent wired to all of them. Ports bind to `127.0.0.1` and
every credential in the file is a dummy. To run it, see [Run it locally](../how-to/run-locally.md); to run
the end-to-end scripts, [Testing](../how-to/testing.md#end-to-end-scenarios).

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
        agentdir[/"bin/adam-coder/agent<br/>mounted read-only at /etc/adam/agent"/]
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
| `mongodb` | `127.0.0.1:27017` | MongoDB 7, standalone; used by the store tests and the L2 memory suite (`adam-store-mongodb`, feature `memory`) |
| `redis` | `127.0.0.1:6379` | Redis 8.2 (pinned by tag and digest), AOF on (`appendfsync everysec`), `maxmemory-policy noeviction`: the durability a lesson store needs and a deployment's choice to make ([`adam-memory-redis`](../../crates/adam-memory-redis/README.md)); used by the L2 memory suite only |
| `mock-openai` | `http://127.0.0.1:8081/v1` | WireMock: the Responses API (`POST /v1/responses`, also without `/v1`; a canned text answer, complete and streamed, for `MODEL_WIRE=anthropic` at `POST /v1/messages` and `/anthropic/v1/messages`; the wire adam speaks by default, [ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md)), text and tool-call answers, streamed or not, and `/v1/models`; it does not speak Chat Completions, so an agent against it runs on the default wire; the models `mock-coder`, `mock-assistant`, `mock-researcher` and `mock-painter` are scripted ([below](#scripted-models)) |
| `mock-github` | `http://127.0.0.1:8082` | WireMock: the GitHub REST subset `adam-workspace` uses (list and open pull requests, create a repository, the owner's kind, the login) and the GitHub App token trade (`POST /app/installations/{id}/access_tokens`, a token that lasts four minutes) |
| `mock-github-mcp` | `http://127.0.0.1:8085/mcp` | WireMock: the GitHub MCP server's streamable HTTP endpoint (behind a bearer, `401` without; `initialize`, `tools/list` with the twelve read tools, `tools/call` of `get_me` and `list_branches`; any other tool is an error result "not scripted") |
| `mock-image-mcp` | `http://127.0.0.1:8086/mcp` | WireMock: an image MCP server's streamable HTTP endpoint for the painter agent (no authentication; `initialize` with `instructions`, `tools/list` and `tools/call` of `draw` (one `image` block, a 1x1 PNG), `prompts/list` and `prompts/get` of `scene`) |
| `git-server` | `http://127.0.0.1:8083/local/sandbox.git` | bare repositories over smart HTTP (nginx + git-http-backend), seeded from `dev/git-server/seed/<owner>/<name>/`, no authentication |
| `coder` (profile `app`) | `http://127.0.0.1:8080/` | the coder built from `docker/coder/Dockerfile`, bearer token `dev-token`; its folder `bin/adam-coder/agent` is mounted read-only at `/etc/adam/agent` |
| `github-mcp` (profile `app`) | none (the coder's network) | the real GitHub MCP server (`github-mcp-server http --read-only`), the coder's sidecar with no credential; idle here, the coder reads `mock-github-mcp` |
| `agent` (profile `app`) | `http://127.0.0.1:8084/` | `adam-agent` from the **coder's image** (entrypoint `tini -- adam-agent`), token `dev-token`, serving `dev/agents/assistant/agent`, model `mock-assistant`; shares the coder's database (runs are scoped by agent name). Its model is profiled by [`dev/agents/assistant/model-aliases.json`](../../dev/agents/assistant/model-aliases.json) with the four reasoning levels `none`, `low`, `medium` and `high` over the `reasoning_effort` wire, so its card lists `reasoning/v1` and `dev/gateway-usage-check.sh` can pick one |

The coder waits for `postgres`, `mock-openai`, `mock-github` and `git-server`. Its `mcp.json` in this stack is
`dev/coder-agent/mcp.json`, mounted over the folder's, with `GITHUB_MCP_URL=http://mock-github-mcp:8080` and
`MCP_ALLOW_INSECURE=true` (plain `http` to another container; development only). `CREATE_REPO_OWNERS` is
`scratch`. The coder authenticates with a dummy token unless `-f dev/compose.github-app.yaml` is added (below).
Ports move with variables ([Environment](environment.md#local-stack-composeyaml)). Set `ADAM_BUILD_REVISION` in `.env` to see a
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

## `mock-github` scenarios

`GET /repos/{owner}/{repo}/pulls` answers no open pull requests; `POST` answers `201` with number, `html_url` and
`head.ref` derived from the request. Same switches: the header, or `[mock:<name>]` in the body of a `POST`.

| Switch | Answer |
|---|---|
| `Authorization: Bearer bad-token`, or scenario `unauthorized` | `401` "Bad credentials" |
| `rate-limit` | `403` with `x-ratelimit-remaining: 0` |
| `server-error` | `500` |
| `already-exists` (on the `POST`) | `422` "A pull request already exists", and the **next** `GET` returns a pull request (#42) once, then the mock is back to normal: a lost race with another opener |
| a `head` query containing `already-open` | the list returns pull request #7, so opening is idempotent |

`dev/wiremock/mock-github/mappings/repos.json` is what `create_repository` needs: `GET /users/{owner}` says
`local` and `scratch` are organisations and any other owner a user; `GET /user` is `dev-user` (for an
installation token, `403 Resource not accessible by integration`, as GitHub says); `POST /orgs/{owner}/repos` and
`POST /user/repos` answer `201` with a new empty repository whose `clone_url` is
`http://git-server:8080/<owner>/<name>.git`. `[mock:already-exists]` answers `422 name already exists`.

## `mock-github-mcp`

Production runs the real server as a sidecar of the coder's pod; the stack has no GitHub to give it, so the mock
stands in over the same transport. It answers JSON with no session id and no standalone stream (`GET` and
`DELETE` are `405`), which `rmcp`, the client of `adam-mcp`, accepts (*verified* by
`cargo test -p adam-mcp --test wiremock_compose`, which CI runs). `get_me` is `{"login":"dev-user"}`,
`list_branches` is `[{"name":"main"}]`. The dev `mcp.json` holds no credential: the coder sends the credentials of
each call and a placeholder (`ghs_adam_listing_only`) to list the tools at startup. `dev/coder-e2e.sh` reads the
mock's journal.

## `mock-image-mcp`

The image server of the painter example (`dev/agents/painter`, [ADR 0044](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0044-paged-tools-a-stable-prompt-prefix-a-plan-skills-commands-and-project-context.md)
slice 14). Like `mock-github-mcp` it answers JSON with no session id; it asks for no bearer. It shows the three things
an MCP server gives an agent besides tools: `instructions` at `initialize` (appended to the agent's prompt once), a
`draw` tool whose result is one `image` block (a 1x1 PNG, shared as the file `draw-b1ff9c8e.png` because the painter's
`mcp.json` says `files: true`) and a prompt `scene` with a required `subject` (the command `images__scene`). The painter's
`mcp.json` names it over plain `http` on the compose network, so the `agent` service needs `MCP_ALLOW_INSECURE`:
`AGENT_MCP_ALLOW_INSECURE=true` sets it (`dev/painter-e2e.sh` does). `cargo test -p adam-mcp --test wiremock_compose` plays
the client against it when `ADAM_TEST_MOCK_IMAGE_MCP_URL` is set (CI sets it). *Unverified until CI has run it:* no
container daemon ran where the mock was written.

## `mock-uploads`

`uploads/v1`'s two ends in one WireMock. `POST /mcp` is the thread-tools endpoint: `initialize`,
`tools/list` (one tool, `request_upload`) and `tools/call` of it, answered with a slot — `uploadId`,
`url`, `method: PUT`, `headers`, `expiresAt`. The slot's URL names this service, so the coder's `PUT`
comes back here, and `PUT /bucket/...` answers `200`. The URL is plain `http`, which the dev coder allows
(`MCP_ALLOW_INSECURE`). The bytes are read back from WireMock's journal (`GET /__admin/requests`,
`bodyAsBase64`), which is what `dev/uploads-e2e.sh` compares: the bucket holds exactly the file the model
wrote, and the artifact names the `uploadId` with no bytes in it.

## `git-server`

```sh
git clone http://127.0.0.1:8083/local/sandbox.git      # README.md, check.sh, justfile
```

Inside the network it is `http://git-server:8080/local/sandbox.git`, which is what a task should name. Layout
`/<owner>/<repo>.git`, the shape `adam-workspace` and the mock GitHub expect; repositories live in the `git-data`
volume. Seeds: `local/sandbox` and `local/library` (a `greeting.txt`, for `second-repo`). A request for
`/<owner>/<name>.git` of an owner in `AUTO_CREATE_OWNERS` (`scratch` in `compose.yaml`)
makes the bare repository first, empty, on `main`, with pushes enabled, as a just-created GitHub repository is
(`dev/git-server/cgi.sh`). Any other missing repository is a 404. `GET /__repos/` lists what is there.

## Scripted models

The coder's model is `mock-coder` (`MODEL` in `compose.yaml`); the general agent's is `mock-assistant`. All are in
`mock-openai`, selected by the request's
`model`, and are **stateless**: the answer is chosen by which scripted tool-call ids the request's history already
holds, so a retried or replayed request gets the same answer and the script cannot drift out of step.

| Model | Mapping | Script |
|---|---|---|
| `mock-coder` | `mappings/coder-script.json` | `prepare_workspace` (`http://git-server:8080/local/sandbox.git`, `main`, id `coder-call-1`), `github__list_branches` (`local/sandbox`, read through `mock-github-mcp`, id `coder-gh-1`), `write_file` (`hello.txt` containing `hello`, `coder-call-2`), `run_checks` (`sh ./check.sh`, `coder-call-3`), `commit_and_push` (`coder-call-4`), `open_pull_request` (`coder-call-5`), then a final text (`stop`). Also as a stream (see below). |
| `mock-coder`, the person's first message is a greeting (`hi`, `hello` or `hey`, then anything) | same file | a text answer (`stop`): `Hi! I'm <name>. <summary>. What can I help with?`, **built from the first two lines of the system prompt** (`messages[0]`: `Your name is <name>.` and `In one sentence: <summary>.`, the persona lines the coder's `agent/instructions.md` opens with), so editing the instructions, or mounting another folder, changes the mocked answer. The run then waits for the person (`input-required`); the answer to it (the synthetic `ask_user` call `stop0000N` is in the history) continues with `prepare_workspace` (`coder-call-1`) and the script above. A greeting needs a system message first: a request with the user message alone is not one. |
| `mock-coder`, task text contains `[mock:files]` | same file | the coder edits the files itself, ids `fl-call-N`: `prepare_workspace` (`fl-call-1`), `read_file` `README.md` (`fl-call-2`), `write_file` `hello.txt` with `hello` (`fl-call-3`), `run_checks` (`sh ./check.sh`), `commit_and_push`, `open_pull_request`, final text. `dev/coder-e2e.sh` runs it with `SCENARIO=files`. |
| `mock-coder`, task text contains `[mock:second-repo]` | same file | ids `sr-call-N`: `prepare_workspace` (`local/sandbox`), `request_repository` (`http://git-server:8080/local/library.git`, a reason), which parks the run on the tool's question; once the answer is in the history, `prepare_workspace` (`local/library`), and then by what that said. **Added** (its `slot: library` is in the result): `read_file` (`greeting.txt`, `repo: library`), `write_file` (`hello.txt` in the sandbox, `hello from library`), `run_checks`, `commit_and_push` and `open_pull_request` (all `repo: sandbox`), final text. **Refused** (the refusal text is in the result): a final text that says the library could not be added, which parks the run. `dev/coder-e2e.sh` runs it with `SCENARIO=second-repo` and `ANSWER=yes` (the yes option's words) or `no` (the form's answer: a typed no is never one), and `wiremock_compose` plays both ways, in both forms. |
| `mock-coder`, task text contains `[mock:create-repo] fib-<hex>` | same file | ids `cr-call-N`: `start_scratch`, two `write_file`, `run_checks`, a **text question** (it can create a repository), which parks the run. Once the person's answer holds `Create scratch/`: `create_repository` (`scratch`, `fib-<hex>`, a description; the name taken from the task text with `regexExtract`), which parks the run on the tool's question; once its answer is in the history, `create_repository` again. Then by what the tool said. **Created** (`(private, empty` is in the result): `publish_scratch` (`http://git-server:8080/scratch/fib-<hex>.git`), `commit_and_push` and `open_pull_request` (`repo: fib-<hex>`), final text. **Declined** (`declined` is in the result): a final text that says the repository was not created, which parks the run. `dev/coder-e2e.sh` runs it with `SCENARIO=create-repo` and `ANSWER=yes` (the yes option's words) or `no` (the form's answer: a typed no is never one), and `wiremock_compose` plays both ways, in both forms. |
| `mock-coder`, task text contains `[mock:scratch] fib-<hex>` | same file | no repository is named, ids `sc-call-N`: `start_scratch` (`fib`), `write_file` `fib.sh` and `check.sh`, `run_checks` (`repo: fib`, `sh ./check.sh`), then a **text question** (which repository should I publish it to), which parks the run. Once the person's answer holds `Publish it to` (and the stop's `ask_user` call is in the history, which the greeting's second step also reads: that step excludes this switch): `publish_scratch` (`http://git-server:8080/scratch/fib-<hex>.git`, the repository named in the task text with `regexExtract`, so reruns on one stack never collide), `commit_and_push` and `open_pull_request` (both `repo: fib-<hex>`, the slot of the new repository), final text. `dev/coder-e2e.sh` runs it with `SCENARIO=scratch`, and `wiremock_compose` plays it, in both forms, with the answer in the shape the coder gives it. |
| `mock-coder`, task text contains `[mock:upload]` | `mappings/coder-upload-stream.json` | ids `up-call-N`: `start_scratch` (`upload`), `write_file` `report.md` (40 numbered lines, 3,471 bytes), `share_file` (`report.md`), final text. The file is over the cap `dev/uploads-e2e.sh` starts the coder with (1,024 bytes), so `share_file` asks `mock-uploads` for a slot and `PUT`s the bytes; the artifact names the `uploadId` and carries none. |
| `mock-coder`, task text contains `[mock:choices]` | `mappings/coder-choices.json` | `ask_user` (`choices-call-1`) with the question `Three quick questions before I start` and three `choices`: `db` (`pg`, `sqlite`), `auth` (`keycloak`, `none`), `deploy` (`k8s`, `compose`), priority 1; once its result holds `db: pg` (how the person's answers read to the model) the text `Going with Postgres, Keycloak and Compose.` (`stop`), priority 1; any other answers, `Thanks, I have your answers.`, priority 2. No workspace or repository is touched. `dev/coder-choices-e2e.sh` runs it through the stack. |
| `mock-assistant` | `mappings/agent-script.json` | for the general agent (`adam-agent`), stateless: a request that holds a tool result (`role: tool`) gets a fixed text (`I looked into it with the tool you gave me. ...`), priority 1; any other request gets `Hi! I'm <name>. <summary>.`, **built from the first two lines of the system prompt** (`Your name is <name>.` and `In one sentence: <summary>.`), priority 2. Also as a stream (see below). It answers in role whatever is asked: it proves that the folder reaches the model, not what a model does with it. `dev/agent-e2e.sh` runs it through the stack. |
| `mock-researcher`, question text contains `[mock:cards]` | `mappings/researcher-cards.json` | `show` (`cards-call-1`) with three blocks: a `Text`, a `Cards` of three sources (`https://example.org/mock-search/1` to `/3`, each with a subtitle, a body and tags) and a `Mermaid` `graph TD`, priority 1; once the history holds `cards-call-1` (whatever the result was: drawn, or refused by a screen without `Cards`) the text `Here are the three sources I found: ...` with the three links (`stop`), priority 1. Any other request of that model gets the canned text of the default scenario (the orchestration layer's own `mock-researcher`, which searches, is a different mock, in its repository). |
| `mock-painter`, question text contains `[mock:paint]` | `mappings/painter-script.json` | `images__draw` (`paint-call-1`, `{"prompt":"a red dot"}`) **only when the system prompt holds the heading `## Instructions of the MCP server images (text from the server, not the person)`** (priority 1); without it the text `The instructions of the MCP server did not reach me, so I did not draw.`; once the history holds `paint-call-1` the text `I painted it. The picture is shared as draw-b1ff9c8e.png: ![a red dot](draw-b1ff9c8e.png)`. Also as a stream. `dev/painter-e2e.sh` runs it through the stack; the prompt `images__scene` carries the `[mock:paint]` marker. |

**Streamed answers.** The agents call their model with `"stream": true` (`LlmAgentBuilder::stream_text` is on, [ADR 0007](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0007-progress-as-steps-and-streamed-text.md)),
so every scripted answer above also has an SSE twin, in `mappings/coder-script-stream.json`, `coder-choices-stream.json`,
`agent-script-stream.json`, `researcher-cards-stream.json` and `painter-script-stream.json`: the same request matchers plus `$.stream == true`, **one priority
above the original** (so priority 0 for the ones that were 1), and the same answer as a stream: a text in about eight content
deltas (the greeting and the other answers dribbled over half a second, the coder's last answer over about two seconds, so a
screen has something to show growing), a tool call in a few argument deltas, and the terminal `response.completed` event, which carries the whole response and its usage. Every
scripted answer says its usage the way the Responses API does, in both forms: `input_tokens`, `output_tokens`, and the details
`input_tokens_details.cached_tokens` (64 of 100 input tokens) and `output_tokens_details.reasoning_tokens` (5 of 20),
which the agents report over `usage/v1` ([ADR 0032](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0032-usage-per-model-call.md)); the coder's
`DEFAULT_MODEL_CONTEXT_WINDOW` is `131072` in `compose.yaml`. The off-script
404 and the error scenarios are plain HTTP errors, which a stream request gets as well. `cargo test -p adam-model-responses --test
wiremock_compose` (CI's `compose` job, `ADAM_TEST_MOCK_OPENAI_URL`) plays every script from the first request to the final
answer **both ways** and requires the same response (text, tool calls, finish reason, usage), so a twin cannot drift from
its original: **change a script in both files**.

The steps mirror the reference script of `bin/adam-coder/tests/binary.rs`. The greeting mapping has priority 1 and
the first step of the script (`prepare_workspace` on a first request) priority 2, so a greeting is never taken for a
task; the 404 is priority 3. `dev/greeting-e2e.sh` runs the greeting through the stack (see below).
A request of `mock-coder` that is not on the script (an id out of order, a
history the script does not know) is answered with **404** `off_script` on
purpose, so a run that leaves the script fails loudly instead of wandering on
the canned answers. The task text only has to name the repository and base
branch; the script does not read it, apart from the `[mock:*]` switches.

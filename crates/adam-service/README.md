# adam-service

The A2A service shared by every agent binary: the run store chosen from `DATABASE_URL`
(PostgreSQL, MongoDB or SQLite), the runtime and its workers, the A2A router, cross-process
notifications where the store has them, the process's common configuration and its exit codes.
`adam-agent` is a composition of this crate and the agent it serves, in one of two profiles (`chat`, and `coder` from `adam-coder`; the `Profile` type and its two shared rules live in `profile`, ADR 0109); what
differs between them (the tools, the files, the credentials) stays in the binary.

It is the generic half of what `adam-coder` used to hold itself, moved and not rewritten: the same
components, the same order, the same drain and the same log lines.

## Where it sits

```mermaid
flowchart LR
  bin["crates/adam-coder, bin/adam-agent"] --> svc["adam-service"]
  svc --> a2a["adam-a2a + adam-a2a-runtime"]
  svc --> rt["adam-runtime"]
  svc --> pg["adam-store-postgres + adam-notify-postgres,<br/>adam-store-mongodb, adam-store-sqlite"]
  svc --> host["adam-host (roles, supervisor)"]
  svc --> oa["adam-model-openai (ModelConfig::client)"]
  bin --> asm["adam / adam-assembly (the agent's files)"]
```

The binary reads its files and its own configuration, assembles its agent, and hands this crate
the agent's name, its card and a closure that registers it on the runtime. Nothing here knows what
an agent does.

## Images

`MODEL_INPUT_MODALITIES` (`text` or `text,image`), `MODEL_IMAGE_MAX_BYTES` (1 to 4,194,304; default 1 MiB), `MODEL_IMAGE_MAX_COUNT` (1 to 32; 8), `MODEL_IMAGE_MAX_SIDE` (64 to 16,384; 4,096) and `MODEL_IMAGE_SOURCES` (a subset of `person`, `workspace`, `mcp`; `person,workspace`) become `ModelConfig::images` and, through `ModelConfig::client`, `OpenAiCompatible::with_input_modalities` for the alias `MODEL` only. An image variable set while the modalities lack `image` is a startup problem that names it (exit 78), and so is `MODEL_OUTPUT_MODALITIES` with `image` (not built for any provider) and `MODEL_IMAGE_MAX_BYTES` times `MODEL_IMAGE_MAX_COUNT` over 32 MiB (`IMAGE_REQUEST_MAX_BYTES`: a request resends every admitted image; the message names both). `ModelConfig` gains a field: a literal of it needs `images: None`. The table is [environment](../../docs/reference/environment.md).

`MODEL_BACKGROUND_WINDOW` (`off`, `soonest`, `2h` or `8h`; default `off`; ADR 0098 slice D10) becomes `ModelConfig::background_window`, and `ModelConfig::client` calls `ResponsesClient::with_background_window` with it, so the client serves a deferred call as an OpenAI background response; without it nothing is deferred and a firing of a schedule runs as a chat turn does, with a log line and a usage note. Any other word, or a window on a wire other than `responses`, is a startup problem (exit 78). `ModelConfig::urgency` (`MODEL_URGENCY_*`) is what the binaries give every agent (`BoundDef::urgency_policy`). `ModelConfig` gains the public field `background_window`: a literal of it needs `background_window: None`.
`MODEL_PEAK_HOURS` (`model.peak_hours`; unset by default; ADR 0098 slice D8, e.g. `Mon-Fri 01:00-04:00,06:00-10:00 UTC`) becomes `ModelConfig::peak_hours` (a new public field: struct literals break), parsed by `adam_model::PeakHours::parse` (UTC only, no holiday calendar, nothing built in); any other form is a startup problem (exit 78). `ModelConfig::client` then wraps the client of any wire in `adam_model::OffPeakClient`, so it declares `Mechanism::OffPeak`; the hours attach to the one gateway the deployment configures. Unset, nothing is declared and nothing changes.
`MODEL_PROVIDER` (`model.provider`: `deepinfra`, `openrouter` or `together`; unset by default; ADR 0098 slice D6) becomes `ModelConfig::provider` (a new public field: struct literals break). Set, `ModelConfig::client` wraps the client of any wire in `adam_model::ProviderClient` (inside the off-peak wrapper), so `serves` lists no more than the provider offers. At startup it is a problem (exit 78, naming `MODEL_PROVIDER`) to name a wire the provider is not declared to speak (DeepInfra with `MODEL_WIRE=responses`, which is also the default wire: set `MODEL_WIRE=chat`), to turn on `MODEL_BATCH`, `MODEL_BACKGROUND_WINDOW` or `MODEL_SERVICE_TIER` for a mechanism the provider does not offer in the shape the client sends (OpenRouter's and Together's batch are their own APIs, background mode is none of the three's, only DeepInfra has a tier and only `flex`), or to use any other word. The tables and their sources are in `adam-model`'s `provider.rs`. Tests: `the_provider_setting_holds_the_client_to_what_the_provider_offers` in `config/tests/urgency.rs`; `bin/*/tests/config_table.rs` carry the key.



The other mechanisms of ADR 0098 are settings too, all off by default. `MODEL_BATCH` (default `false`) becomes `ModelConfig::batch`: `ModelConfig::client` calls `ResponsesClient::with_batch`, `OpenAiCompatible::with_batch` or `AnthropicClient::with_message_batches`, so a `bulk` call is served by the provider's batch; on `MODEL_WIRE=chat` it is `OpenAiCompatible::with_batch` (slice D12; mixed batches stay on `responses`). `MODEL_SERVICE_TIER` (`flex` or `spot`) becomes `ModelConfig::service_tier` and `MODEL_TIER_BUDGET_RETRIES`, `_BACKOFF`, `_MAX_WAIT` become `ModelConfig::tier_budget` (`fall_back` is `MODEL_URGENCY_FALLBACK=nearest`); `client` calls `OpenAiCompatible::with_service_tier` and `with_tier_budget`. A tier, or a budget without a tier, on a wire other than `chat` is a startup problem. `MODEL_JOB_MAX_WAIT` becomes `ModelConfig::urgency.job_max_wait` (`UrgencyPolicy::job_max_wait`): the most a run waits on one provider job, which `LlmAgent` enforces (the job is cancelled and the call escalates). `ModelConfig` gains the public fields `batch`, `service_tier` and `tier_budget`, and `adam_model::UrgencyPolicy` gains `job_max_wait`: a literal of either needs them.

`MODEL_URGENCY_DEFERRED_ORDER` (`tier-first`, the default, or `off-peak-first`) becomes `ModelConfig::urgency.deferred_order`: which of the service tier and `MODEL_PEAK_HOURS` a deferred call tries first when both are on (with `off-peak-first` a call inside the peak hours parks instead of making the tier request). Any other word is a startup problem. `adam_model::UrgencyPolicy` gains `deferred_order`: a literal needs it.

`default_si_memory_dir` (`adam_service::default_si_memory_dir`) is where L1 lives when `SI_MEMORY_DIR` is unset: a `memory` folder in `$STATE_DIRECTORY`, else `$XDG_STATE_HOME/adam`, else `.adam` under the agent folder (`.adam` in the working directory with none).

`parse_reviewer_model` and `reviewer_model` (`adam_service`) read `MEMORY_PROMOTION_REVIEWER_MODEL`, `_BASE_URL`, `_API_KEY` and `_WIRE`: the built-in pass's judge is a model of its own, all or nothing (never the deployment's gateway and key lent to another alias), and the deployment's model judges only when none is configured. `promotion_evidence(store, scope, settings)` (`adam_service::promotion_evidence`) builds the `Evidence` adapter the store of `MEMORY_URL` names (PostgreSQL, which creates its table, MongoDB or Redis), or `None` when none is named or it cannot be reached, so both binaries file the promotion pass's evidence in L2. `with_promotion(agents, PromotionRun { pass, schedule, audience, timeout })` (`adam_service::with_promotion`) registers the promotion run of the agent (`PromotionAgent`, ADR 0096) on its runtime and adds the `promotion` worker component that makes the open run match the cron at start. Both binaries call it when `MEMORY_PROMOTION` is not `off`.

## The process

## The process

```mermaid
sequenceDiagram
  participant B as binary (main)
  participant S as serve
  participant P as Postgres
  participant H as Host (adam-host)
  B->>B: parse the configuration, read the agent's files, assemble the agent
  B->>S: serve(config, Agents { name, card, register, options, inbound, child_sessions }, shutdown)
  S->>S: open the pool without connecting (PgStore::connect_lazy)
  S->>S: PgNotify (LISTEN/NOTIFY) as LiveSignals
  S->>S: Service::new_with(register(Runtime::builder(store)), name, options, live)
  S->>S: every helper of child_sessions is registered, else ServeError::ChildSessions (78), and the card lists the extension
  S->>P: connect, migrate
  S->>S: bind LISTEN_ADDR, log `listening` (addr, role, workers, worker_id)
  S->>H: the components of the role
  H-->>S: shutdown: drain the server, let the steps finish, flush notify
  S-->>B: Ok(()), or the first error
```

```mermaid
stateDiagram-v2
  [*] --> Connecting
  Connecting --> Listening: migrated, bound
  Connecting --> Failed: no card, a helper of child-sessions/v1 not registered (78), the store down or schema refused, address taken
  Listening --> Draining: the shutdown future resolves
  Listening --> Failed: a component stops on its own
  Draining --> [*]: components stopped, notify flushed
  Failed --> [*]: the others are stopped the same way, the error is returned
```

| Role | Components | Also |
|---|---|---|
| `all` (default) | `a2a-server`, `worker`, `notify` | |
| `control-plane` | `a2a-server`, `notify` | the runtime knows the agent, and the helpers of `child-sessions/v1`, as starters only: no model, no tools |
| `worker` | `worker`, `health`, `notify` | `/healthz` on `LISTEN_ADDR` (and `GET /internal/activity`, bearer-protected, while `ACTIVITY_LISTEN_ADDR` is unset), no A2A |

With `ACTIVITY_LISTEN_ADDR` set, every role also runs `activity` (in the control-plane tier on `all` and `control-plane`, in the
worker tier on `worker`): the activity route alone on its own listener ([below](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-service/README.md#get-internalactivity)).
That route also records the PostgreSQL pool as OTel gauges (`adam.store.pool.*`, [`store_pool`](src/store_pool.rs)).

`notify` exists only for a Postgres store: SQLite's signals are in-process (`LocalNotifier`) and
MongoDB has none, so a worker polls.

A binary adds components of its own with `Agents::worker_component(name, |store, stop| async { .. })`: they
join the worker tier, so they run in `all` and `worker` and never in `control-plane`, and the host stops them
with the workers. The closure is given the store `serve` connected and the token that says "stop"; the rules
are the host's (return when the token is cancelled; one that returns early, or with an error, stops the process
with a host error). The coder's sweep of the workspaces of finished runs is one.

`notify` (Postgres only) is the `adam-notify-postgres` listener and publisher: live events and wake-up/cancel signals cross
processes over `LISTEN`/`NOTIFY`, so a worker takes a run another process started at once and a control plane
streams the progress of a run a worker steps. It is a latency optimisation: polling stays on and correctness
never depends on a notification. With a worker it stops after the worker, then flushes what is queued (best
effort, like any notification).

`Agents::access_tiers` (`access-tier/v1`) makes the backend read, check and say the tier of a message, and `serve` lists the extension on the
card with those tiers unless the card lists it already (the coder lists its own, the same tiers). `parse_access_tier` reads a `MAX_ACCESS_TIER`-style variable
the same way for every binary. The agent keeping to the tier is its own: the coder's `TierSource`, or `adam_assembly::AccessTierSource` for a folder agent.
`serve` lists `uploads/v1` on every card too (no params); the largest inline upload is `limits.max_inline_upload_bytes`, else `UPLOADS_INLINE_MAX_BYTES`
([`inline_upload_threshold`]), and a tool that holds a file reads it from there.
`serve` lists `file-refs/v1` (no params) when `MODEL_WIRE` is `responses` or unset (`ServiceConfig::file_refs`: the Responses client names a file to the gateway by id; `chat` and `anthropic` refuse one, so their card promises none), and the card builder then lists the file types after `text/plain` in `defaultInputModes`.

The service backend serves one agent, `Agents::name`: a task is a run of that agent. Several services
may share one database, each under its own name, because a run of another agent is refused
(`RuntimeTaskBackend`) and a worker claims only the agents it registered.

## Exit codes

`exit_code` walks the error chain from the outside in and returns the first code that fits, so a supervisor
can tell a deployment that is misconfigured (do not restart) from one whose database is down (restart later)
from a bug. The values are those of BSD `sysexits.h` (*unverified*, from memory; the header is not part of this
repository's sources).

| Code | Name | Root cause |
|---|---|---|
| 0 | | clean shutdown after a signal |
| 78 | `EX_CONFIG` | `ConfigError`, `OpenAiConfigError`, `ServeError::NoCard`, `ServeError::ChildSessions`, `ServeError::AgentModes`, `ServeError::PersonKeys`, `ServeError::ActivityWithoutTokens`, or any error whose class is `Invalid` (including what a binary classifies with `exit_code_with`: a mistake in the agent's files) |
| 69 | `EX_UNAVAILABLE` | a `Transient`, `RateLimited` or `Conflict` error: the store, an MCP server |
| 71 | `EX_OSERR` | an `io::Error`, `ServeError::Bind`: a port that cannot be bound |
| 70 | `EX_SOFTWARE` | `HostError` (a component stopped, panicked or ended while still needed), a panicked task, a `Corrupt` or `Internal` error |
| 64 | `EX_USAGE` | not from the walk: a binary's `export` command line that `export::parse_args` refuses (feature `export`) |
| 1 | | anything else |

A `HostError` decides whatever its source is: an `io::Error` from the server is not a 71, and a store error
from a worker not a 69.

## Features

| Feature | Default | Adds |
|---|---|---|
| `mcp` | no | `McpSettings` (brings `adam-mcp` for `McpPolicy`) |
| `export` | no | the `export` module (brings `adam-export`) |
| `pgmq` | no | `ADAM_STORE_WRITE_PATH=queue` (turns on `adam-store-postgres/pgmq`); the shipped binaries and the image do not enable it |

## Who the person is (`PERSON_*`)

`PersonSettings` reads `PERSON_*` ([list](../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications-03.md#who-the-person-is-identityv1-roles-that-serve-a2a)); `serve` builds the gate over `HttpKeys`; `HttpLeases` leases their token.

## The process's own leaf (ADR 0109)

| Item | What it is |
|---|---|
| `LeafConfig` | `LEAF_SOURCE` (`none`, the default; `issuer`; `files`) and its settings, parsed by `ServiceConfig` for every profile and role |
| `LeafSource` | the port, from `adam-leaf` in the public stream repository: `issuer` (`leaf/v1`) and `files` are its adapters; a host binary may give its own |
| `Signing` | an `Arc<LeafHolder>`: `Signing::start(&LeafConfig)` spawns the renewal, `signer()` hands out a `CallSigner`, `ready()` is the readiness check |
| `LeafSigned` | the `ModelCredentials` of `MODEL_AUTH=leaf`: it signs the body of each call, a message up to `MESSAGE_MAX` (4,096 bytes), else a stream of `STREAM_CHUNK` chunks with a `Stream-Header`, valid for `CALL_TTL` (60 s); it never sends an unsigned call |
| `leaf::readiness` | `GET /readyz`: 503 without a valid leaf, 200 with one; `Agents::signing` makes `serve` mount it beside `/healthz` |
| `harden::forbid_dumps` | the process is made non-dumpable first thing in `main` (`adam_leaf::forbid_memory_dumps`); `Dumps::log` says the result once the logger is up |

A binary starts `Signing` once, gives it to the model client (`ModelConfig::with_signing`) and to `Agents::signing`, so the
client and the readiness route follow the same holder. `ModelConfig::client` for `MODEL_AUTH=leaf` without it is an error
(`HttpConfigError::NoLeaf`). The `CallVerifier` port of an incoming call comes with `/rpc` and is not here. Tests:
`tests/leaf_signing.rs`.

## The shared table and the start (ADR 0099)

`adam_service::KEYS` is the table of the rows both agents read (a `&[adam_config::Key]`); `settings::take_config_flag`, `load`,
`lookup` and `log_in_force` are the start of a binary: take `--config`, load the file under the environment, read the
parsers through the result (the deprecated aliases, `DEPRECATED_ALIASES`, stay environment only), and log the file and the
key names it gave. `logging::env_filter_from` reads `RUST_LOG` through a lookup. `ConfigErrors` converts into `ConfigError` (exit 78).

`config_cmd` is the `config` command both binaries share (ADR 0099, slice C3): `parse` takes the arguments after `--config`
is taken off, `run` answers on the writers it is given and returns the exit code. `config print [--sources]` shows the
configuration in force with every secret as `<redacted>`; `config print --emit-file [PATH]` writes a file with `${VAR}`
references for the environment (to `PATH`, which must not exist, or to standard output); `config check` loads the file and
runs the binary's own parser over the result, lists every problem and exits 78, or 0. A wrong command line is 64. Nothing in it
starts a logger, a listener or a connection.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-service/README.md):

- [API at a glance](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-service/README.md#api-at-a-glance)
- [Environment](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-service/README.md#environment)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-service/README.md#tests)
- [`GET /internal/activity`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-service/README.md#get-internalactivity)

`A2A_SCHEDULES` (`a2a.schedules`, off by default), with `A2A_SCHEDULES_MAX_PER_CALLER`, `A2A_SCHEDULES_MIN_INTERVAL_SECS` and `A2A_SCHEDULES_MAX_PROMPT_BYTES` (`SchedulesSettings`): `serve` registers the agent's scheduler if the binary did not, serves `schedules/v1` on the backend and lists it on the card (a role that runs the control plane).

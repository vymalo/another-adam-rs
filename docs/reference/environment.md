# Environment variables

The one binary, `adam-agent`, is configured by the environment (the profile `ADAM_PROFILE=chat|coder` picks which settings it reads, ADR 0109: a setting of the other profile is exit 78, and so is any other profile name), and optionally by a file under it
([ADR 0099](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0099-adam-is-configured-by-a-file-and-the-environment-overrides-it-and-carries-the-secrets.md)).
`--config <path>`, else `ADAM_CONFIG`, else `/etc/adam/adam.yaml` when it exists, names a YAML or JSON file; each variable
below is also a key in it (dotted snake_case, `MAX_PROCESSES` is `limits.max_processes`), the environment wins, a blank
variable is unset, and a secret is written as `${VAR}` or `${file:/path}`. With no file, nothing changes. The keys are
the table `adam_coder::config::keys()` and `adam_agent::config::keys()` (the shared rows are `adam_service::KEYS`), and
a test keeps this page and those tables listing the same names; the other binaries (`adam-egress`,
`adam-git-sandbox`) stay environment only. A value that is a number or a word (`RUN_RETENTION_DAYS`, `COMMAND_MEMORY_MAX`,
`MODEL_PARK_LIMIT`) is a string in the file: write `"30"`. Problems are reported all at once at startup
(`invalid configuration`, exit 78). `adam-agent config print` shows what is in force for the profile `ADAM_PROFILE` names (`chat` by default, or `coder`)
(`--sources` names each value's layer, every secret is `<redacted>`), `config print --emit-file` writes a file from the
environment with `${VAR}` references, and `config check` validates without serving (exit 0 or 78). The JSON Schema of the
file is [`adam-coder.config.schema.json`](adam-coder.config.schema.json) and [`adam-agent.config.schema.json`](adam-agent.config.schema.json),
generated from the same tables, with examples in `config-examples/` ([coder, minimal](config-examples/adam-coder.minimal.yaml) (also [as JSON](config-examples/adam-coder.minimal.json)), [coder, full](config-examples/adam-coder.full.yaml), [agent, minimal](config-examples/adam-agent.minimal.yaml), [agent, full](config-examples/adam-agent.full.yaml)). Sources of truth: `crates/adam-service/src/config/` (the common ones),
`crates/adam-coder/src/config.rs`, `bin/adam-agent/src/config.rs`, `crates/adam-env-kubernetes/src/settings.rs`,
`bin/adam-egress/src/config.rs`, `crates/adam-git-sandbox/src/config.rs`, and for the one
row below `crates/adam-notify-postgres/src/lib.rs`.
The chart sets these from its values: it renders every setting that is not a secret into the `adam.yaml` ConfigMap it mounts at `/etc/adam/adam.yaml`, and the pod's environment keeps the secrets (each named in the file as `${VAR}`), `ROLE`, `RUN_POD_INSTANCE`, `WORKER_ID`, `RUN_POD_NAMESPACE` and `config.extraEnv`, which still wins over the file ([chart README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/deploy/coder/README.md#settings-are-a-file)). Secrets are never in
files or logs; they are `SecretString`s and absent from `Debug`.

The roles that run workers (`all`, `worker`) read everything below except where a row says otherwise.
A `control-plane` reads only `ROLE`, `DATABASE_URL`, the `ADAM_DATABASE_*` settings, `NOTIFY_LOCAL_ONLY`, `A2A_BEARER_TOKENS`, `PUBLIC_URL`, `LISTEN_ADDR`,
`ADAM_AGENT_DIR`, the `SESSION_*` limits and the optional `A2A_PUSH_*`, `A2A_CARD_SIGNING_*`, `A2A_BINDINGS` and `A2A_DOCS`, and a chart may set the rest for every role.

### The store `DATABASE_URL` selects

`adam-service` chooses the adapter from the scheme ([ADR 0053](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md),
decision 3). Every adapter is built into the binaries; a library build can take only the one it
needs (`store-postgres`, `store-sqlite`, `store-mongodb` features of `adam-service`).

| `DATABASE_URL` | Store | Signals across processes | Roles |
|---|---|---|---|
| `postgres://…`, `postgresql://…` | `adam-store-postgres` | `LISTEN`/`NOTIFY` (`adam-notify-postgres`) | `all`, `control-plane`, `worker` |
| `mongodb://…`, `mongodb+srv://…` | `adam-store-mongodb`; the path is the database (`adam` when it names none) | none: workers poll | `all`, `control-plane`, `worker` |
| `sqlite://<path>` | `adam-store-sqlite`; one file, one process, WAL | in-process (`LocalNotifier`) | **`all` only** |
| anything else | — | — | exit 78, naming the scheme |

`sqlite:///var/lib/adam/adam.sqlite` is an absolute path; `sqlite://adam.sqlite` and
`sqlite://./adam.sqlite` are relative to the process's working directory; `sqlite://` with no path
is exit 78. The file's `<path>.lock` refuses a second process, and a file stamped with a schema
version newer than the binary's is refused ([store adapters](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/store-adapters.md#sqlite)).

## The pages

The variables are on these pages, in this order:

1. [The store, the server and the limits](environment/01-the-store-the-server-and-the-limits.md)
2. [The model gateway](environment/02-the-model-gateway.md)
3. [Model profiles, images, MCP servers and logs](environment/03-model-profiles-images-mcp-and-logs.md)
4. [Optional A2A features, signing, traces and notifications](environment/04-a2a-features-signing-traces-and-notifications.md)
   - [The check of a call on `/rpc`, and who the user is](environment/04-the-check-of-a-call-on-rpc.md)
   - [The person's lease key](environment/04-the-person-lease-key.md)
5. [The agent folder and export](environment/05-the-agent-folder-and-export.md)
6. [The coder](environment/06-the-coder.md)
7. [The egress proxy, the git sandbox and the local stack](environment/07-the-egress-proxy-git-sandbox-and-local-stack.md)

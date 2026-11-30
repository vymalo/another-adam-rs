# 0099. adam is configured by a file, the environment overrides it, and the environment carries the secrets

Status: **Accepted** (2026-11-29). The owner said on 2026-11-29:

> *"Before I tell you about the gateway, I wanted to point out that I don't like adam being configured with env variables. In 2026, for all my apps, I use yaml or json. Env are only for secrets, interpolated in config files. I find sense in having a .yaml or .json to configure adam along the env, the env naturally taking precedence if defined"*

and answered three questions the same day:

* which env names override the file: *"Keep today's names"*;
* how a secret gets in: *"${VAR} and file refs"*;
* what the chart renders by default: *"A config file"*.

The slices are built (C1 to C5, see [Amended](#amended-2026-11-30-slice-c5)). The evidence, the full variable-to-key table and what each slice must prove are on the agent page:
[0099, the evidence](../../.agents/docs/decisions/0099-adam-is-configured-by-a-file-and-the-environment-overrides-it-and-carries-the-secrets.md).

## Answer

`adam-coder`, `adam-agent` and the three small binaries read an optional **`adam.yaml`** (or `.json`). Every setting
that is an environment variable today is also a key in it, and **the environment still wins**: a deployment that sets
only variables runs unchanged. A secret is never written in the file; it is a reference, `${MODEL_API_KEY}` or
`${file:/run/secrets/model-key}`. The chart renders the file as a ConfigMap by default, and its pods carry only the
secrets in their environment.

| Decision | In one line |
|---|---|
| Where | `--config <path>`, else `ADAM_CONFIG`, else `/etc/adam/adam.yaml`; none of them present means no file |
| Format | YAML or JSON, by extension; an unknown key is exit 78 |
| Precedence | built-in default, then the file, then the environment (today's names), then a flag |
| Names | one table maps each variable to one key (`MAX_PROCESSES` is `limits.maxProcesses`); a test keeps it whole |
| Secrets | only as `${VAR}` or `${file:/path}`; a literal in a secret key is exit 78; never logged |
| Schema | a JSON Schema published from the same table |
| Agent folder | unchanged: the folder is what the agent is, the file is how this deployment runs it |
| Chart | an `adam.yaml` ConfigMap, a checksum annotation, secrets stay Secrets |
| Reload | none: a change is a restart |
| Migration | no file, no change; `config print` shows what is in force |

## Context

Today 148 environment variables configure the two agents and the three small binaries
([the list](../reference/environment.md)). Nine of them are secrets. The rest are numbers, switches, URLs and lists
that an operator would rather read as a document: a list of allowed webhook prefixes, a JSON object for the model
request, a set of limits that belong together. The chart already turns its values into those variables one by one, and
three settings are already files of their own (`MODEL_ALIASES_FILE`, `ADAM_EXTRA_MCP_FILE`, `ADAM_REFERENCES_FILE`),
so the pattern of a mounted file with a checksum annotation is in use.

Every parser already takes a lookup function, `name -> Option<String>`, not the process environment itself. That is the
seam: the file is one more source behind the same function.

```mermaid
flowchart LR
  F["--config / ADAM_CONFIG / /etc/adam/adam.yaml"] --> P[parse, refuse unknown keys]
  P --> I["interpolate ${VAR} and ${file:...}"]
  I --> T["key table: key to variable name"]
  T --> L{lookup name}
  E[process environment] --> L
  D[built-in defaults] --> L
  L -->|env, else file, else default| C[today's parsers]
  C --> R[Config, or exit 78 with every problem]
```

## Decision

1. **Location.** `--config <path>` wins, then `ADAM_CONFIG`, then `/etc/adam/adam.yaml`. A path that was *asked for*
   and is missing is exit 78; the default path missing is no file. Never the working directory, never an agent folder:
   a repository must not declare how the deployment runs (the same rule as the hook programs file). The file is at most
   1 MiB.
2. **Formats.** YAML and JSON, chosen by the extension (`.yaml`, `.yml`, `.json`); any other extension is exit 78. Both
   give the same configuration. The workspace has no YAML parser today; slice C1 picks one that implements YAML 1.2,
   so `no` and `on` are strings, and limits aliases.
3. **Strict.** A key that is not in the table is exit 78, with the closest known key named. A value of the wrong kind
   (a string where a number goes) is exit 78. Every problem is listed at once, as for the variables today.
4. **Precedence.** Built-in default, then the file, then the environment, then a command-line flag where one exists
   (today only `--config`). A variable that is set but blank counts as unset, as today, so it does not blank the file's
   value; delete the key to clear it.
5. **One table.** A single list in code gives, for each setting, its key, its variable name, its kind, whether it is a
   secret and its one-line meaning. The loader, the schema, `config print` and the reference page are generated from it.
   A test proves each variable the parsers read is in the table once, each table row is read by a parser, and the
   reference page lists the same names. A rename is a new key with the old one read as a deprecated alias for one
   release.
6. **Secrets.** A string in the file may hold `${VAR}` (the process environment, unset or blank is exit 78) and
   `${file:/abs/path}` (a mounted file, at most 64 KiB, trailing newlines removed, unreadable or empty is exit 78).
   `${VAR:-default}` is allowed except in a secret key. A secret key (nine today) must contain a reference; a literal
   there is exit 78, naming the key and never the value. A database or memory URL that carries no password may be
   literal. `$${` writes a literal `${`; any other `${` that is not a valid reference is exit 78, not text. A value is
   not scanned again after it is substituted. Resolved values are never logged and never in `Debug`. Secrets in the
   environment (`MODEL_API_KEY=...`) keep working: the environment is the secret channel.
7. **Schema.** `docs/reference/adam-config.schema.json`, generated from the table, committed, and checked equal to the
   generated one in CI. A file starts with a `# yaml-language-server: $schema=...` line so an editor validates it, and
   CI validates the repository's examples and the chart's rendered file against it.
8. **The folder keeps its own files.** The agent folder (`instructions.md` front matter, `mcp.json`, the card, skills,
   subagents, commands) says what the agent *is*; the file says how *this deployment* runs it: stores, ports, limits,
   the model gateway, allow-lists, the secrets' sources. The folder may only narrow a deployment ceiling, as it does
   now (`limits.max_parallel`, `si_memory`). The deployment's file never holds instructions or MCP servers, and
   `mcp.json` keeps its own `${VAR}`.
9. **Chart.** By default the chart renders the values into an `adam.yaml` ConfigMap, mounts it at
   `/etc/adam/adam.yaml`, and adds a `checksum/config` annotation so a changed value rolls the pods. The secrets stay
   Secrets and reach the pod as the variables the file names; per-pod identity (`WORKER_ID`, the role of a split
   workload) stays a variable. `config.extraEnv` stays and wins. For one release `config.mode: env` renders exactly as
   today. This **changes what `deploy/coder` renders**, which another repository reads
   ([the announcement](#slices)).
10. **No hot reload.** A change is a restart. Pools, listeners, keys and limits are built once; a running run holds
    seats and journal entries made under the old values; a ConfigMap update reaches pods at different times, so a
    reload would run a mixed fleet; and a bad edit would be refused at start and not applied silently. The
    checksum annotation makes the restart automatic. Files that are read at each call (a token file) stay so.
11. **See what is in force.** `adam-coder config print` and `adam-agent config print` print the effective configuration
    with each secret as `<redacted>` and, with `--sources`, which layer each value came from. `config check` validates
    and exits 0 or 78 without serving. `config print --emit-file` writes an adoptable `adam.yaml` from the current
    environment, secrets as `${NAME}` references, for moving an env-only deployment.
12. **Migration.** No file and no `ADAM_CONFIG` is today's behaviour, byte for byte. The `adam-upgrade` skill gains a
    row for the file, the table and the chart change. The startup log names the file in force and how many keys it set,
    never a value.

## Slices

| Slice | Delivers | Proof |
|---|---|---|
| C1 | `adam-config` crate: discovery, YAML and JSON, strictness, interpolation, the layered lookup; one binary wired | precedence, interpolation and exit 78 cases; a JSON and a YAML file give equal configuration; an alias bomb is refused |
| C2 | the table for every variable (148), the three small binaries and both agents read through it | every variable read is in the table and the reverse; with the file alone each key gives what its variable gives |
| C3 | the schema, `config print`, `config check`, `--emit-file` | the committed schema equals the generated one; a printed secret is never in the output |
| C4 | the chart's ConfigMap, `config.mode`, the checksum, new goldens | the rendered file passes `config check`; `render-check.sh` and five new goldens; the platform re-renders |
| C5 | the docs, the `adam-upgrade`, `adam-coder-deploy` and `adam-agent-folder` skills, the crate README | `docs-check` and the skill checks pass |

**The pull request of C4 must say**, in its title and body, that it changes the render of `deploy/coder` (a contract),
list the five goldens that change (`combined`, `run-pods`, `a2a-split`, `cache`, `database-pool`), say what moves (the
non-secret variables leave the pod's environment, a ConfigMap `adam.yaml`, a mount and a `checksum/config` annotation
appear), and that no value was renamed. The platform repository (`vymalo/another-agentic-platform`) must then re-render
its parity goldens from this chart at the new revision with its `tools/adam-parity/regen.sh` and review the diff, or
pin `config.mode: env` for the release in which it is still there.

## Consequences

* An operator reads and reviews one document; a diff of a values file is a diff of the file the process reads.
* The environment still beats the file, so an incident fix is `kubectl set env`, and nothing in use today breaks.
* One table is a new thing to keep whole; the tests make a missing row a failure and not a surprise.
* A secret that is only ever a reference cannot be committed by accident; the cost is that a file alone does not start
  a process whose secrets are missing, which is the point.
* Logging and tracing are set up before the configuration is read today; the file must be read first, so a file
  error is printed plainly on standard error.
* The chart's pods no longer show their settings in `kubectl describe`; `config print` does.
* A second deprecation to carry for one release (`config.mode`), and a YAML dependency to audit.

## Alternatives rejected

* **TOML.** The owner uses YAML and JSON everywhere, and the chart's values are YAML. A third format doubles the tests.
* **Environment only, as today.** It is what the owner asked to leave: structured settings (lists, objects) are strings
  in variables, and a reviewer cannot see a deployment in one place.
* **A mechanical mapping, `ADAM__MODEL__BASE_URL` for `model.baseUrl`.** The owner chose to keep today's names, which
  are what every deployment, chart and runbook already use; two names for one setting is a trap.
* **Hot reload.** See decision 10.
* **Deriving the schema from serde structs (`schemars`).** There are no configuration structs: the parsers read
  strings through a lookup. Writing structs would be a second definition of every range and default; the table is the
  one definition.

## The owner's answers (2026-11-29)

Asked the four open questions the same day, the owner answered, and these override the decisions above where they differ:

1. **Keys are snake_case** (*"snake_case"*): `model.base_url`, `model.context_window`, `store.write_path`,
   `a2a.bearer_tokens`. The keys read like today's variables in lower case; the chart's own values keep their camelCase.
2. **No escape** (*"No escape"*): the chart switches to the `adam.yaml` ConfigMap in one step, with no `config.mode: env`.
   The C4 pull request says so, and the platform renders its parity goldens again at that revision.
3. **A blank variable is unset** (*"No, blank is unset"*): as decision 4 says, a blank variable never clears the file's
   value.
4. **The three small binaries stay env-only** (*"Stay env-only"*): `adam-egress`, `run-signer` and `adam-git-sandbox` keep
   their few variables. Only `adam-coder` and `adam-agent` read the file, and C2 shrinks by their 14 keys.

## Amended (2026-11-29, slice C3)

* **One schema for each binary**, not one for both: the two tables differ (140 and 99 keys), so the files are
  `docs/reference/adam-coder.config.schema.json` and `docs/reference/adam-agent.config.schema.json`, generated from each
  binary's table and checked equal to it by a test (decision 7, the name). A JSON file may carry a top-level `$schema`
  string, which names the schema and sets nothing.
* **`config print`** shows the layer of each value with `--sources`, as decision 11 says; `config print --emit-file` writes to
  standard output, or to a path that must not exist.

## Amended (2026-11-30, slice C4)

* **No `config.mode: env`** (the owner's answer 2, applied): decision 9 and the slice table's "`config.mode`" are dropped. The chart
  renders the file in one step; no chart value is renamed.
* **Two ConfigMaps in `topology: split`**, one for the front and one for the worker, in place of one shared file: each pod's file holds
  what its environment held, so no pod names a secret it does not have. `ROLE`, `RUN_POD_INSTANCE`, `WORKER_ID` and `RUN_POD_NAMESPACE`
  stay variables; the file names each secret as `${VAR}` and the Secret still reaches the pod as that variable.

## Amended (2026-11-30, slice C5)

* **The docs and skills tell the truth** (done): the [environment reference](../reference/environment.md) says every variable has a key,
  the environment wins and a secret is `${VAR}` or `${file:/path}`, and links both schemas and the examples; the `adam-upgrade` skill has
  a row for the file and the chart change, `adam-coder-deploy` and `adam-agent-folder` say how to see (`config print --sources`) and
  check (`config check`) the settings; the how-to for upgrading a deployment says where the pod's settings went. This closes
  slices C1 to C5.

# The coder (11)

| Variable | Meaning | Default |
|---|---|---|
| `RUN_POD_CPU_GUARD_WARMUP_SECS` | samples this long after the pod is ready are ignored; 0 to 900 | `120` |
| `RUN_POD_CPU_GUARD_WARN_SECS` | rule R2, warn only: high CPU for this long even with tool activity is logged, never stopped; `0` is off, else 600 to 86400 | `0` |

### Removed, ignored with a warning

The coder no longer uses OpenCode (ADR 0038),
nor a repository's devcontainer on a container engine (ADR 0052,
a hard cutover). These variables are **not read and not refused**: a deployment rendered from an older chart still sets
one, and nothing is less safe without it. For each one that is set, the process logs one warning that names the variable
(never its value), in every role, once the configuration is valid: a start that fails validation (exit 78) does not warn.

| Variable | Was |
|---|---|
| `OPENCODE_MODEL` | model alias OpenCode used through the same gateway (default `MODEL`) |
| `OPENCODE_COMMAND` | the ACP program and arguments (default `opencode acp`) |
| `OPENCODE_BINARY` | the native OpenCode executable mounted into containers |
| `DEVCONTAINER_RUNTIME` | `off` or `podman`: where a run's commands ran. **The one exception**: the value `podman` is exit 78, with a message naming ADR 0052, because that deployment asked for the removed path. Every other value is ignored with a warning |
| `CONTAINER_HOST` | the address of the container engine's service |

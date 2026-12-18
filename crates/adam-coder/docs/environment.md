# The repository's environment

`use_repository_environment` (`tools::environment`) runs the repository's `onCreateCommand`,
`postCreateCommand` and `postStartCommand` in the new pod, once per pod, in 10 minutes in all
(`tools::lifecycle`; `ToolEnv::session` runs them again for a pod the idle sweep recreated).

`containerEnv` and `remoteEnv` become pod variables. A repository may add but never replace one
(`ToolEnv::reserved_variables` lists the names). One collision refuses the whole set and names the
variable, never a value.

A changed file takes effect at the next call that asks for the session. A refused file fails that
call closed and leaves the pod alone.

## Restart record (ADR 0052)

The run's notes (`RunNotes::setup`) on the volume hold the plan's image, slot, file, digest and a state,
written before the pod is touched. If it cannot be written, the call is refused and nothing runs.

| State at restart | Result |
|---|---|
| `done`, pod still there | nothing runs |
| `done`, pod gone, or `pending` | the commands run once |
| `running`, pod still there | the pod is recreated and the commands run there |

`off: true` clears the
record. Tests: `tests/repository_environment.rs`.

## Default dev container (slice 7b)

A repository with no `devcontainer.json` may set `.adam/environment.json` to `{"workspace": true}`. It
then runs the deployment's `workspace` image (`RUN_POD_WORKSPACE_IMAGE`) with no command or variable. Its own
`devcontainer.json` wins. A deployment with no pinned image refuses the opt-in naming the variable; a value
not `<name>@sha256:<64 hex>` exits 78.

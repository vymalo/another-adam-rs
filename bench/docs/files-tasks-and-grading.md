# Files: tasks and grading

Part of the [bench guide](../README.md). Paths are under `bench/lib/`.

| File | What |
|---|---|
| `toml.mjs` | the TOML subset of `task.toml` |
| `task.mjs` | the task format and its validator |
| `upstream.mjs` | the pinned clone of the public tasks and `SHA256SUMS` |
| `mine.mjs` | the miner |
| `own.mjs` | own tasks: spec, the image's Dockerfile, the task directory built from a clone |
| `lint.mjs` | the statement lint |
| `select.mjs` | seeded stratified selection, the lock files |
| `tasks-cli.mjs` | `bench tasks ...` |
| `grade.mjs` | patch collection and grading by replay |
| `envcheck.mjs` | the environment check |
| `containers.mjs` | the `Containers` interface. `HostContainers` runs `docker run --rm --pull=never ...` (arguments from the pure `buildRunArgs`); `FakeContainers` is for tests. A mount source is a host path: a slot's work directory is `$BENCH_HOME/work/<slot>`, mounted at `/work` |
| `tarstream.mjs` | what a container wrote, as a tar stream parsed with limits |
| `base.mjs` | a task's base: its repository with the dependency links, made in the slot's work directory for each run, and the host's own copy once per (task, image, workdir). The host copy's tree must equal the container's, which assumes the image's git normalises like the host's (`core.autocrlf=false`, `attributesFile=/dev/null`, `fsmonitor=false`) |
| `gitops.mjs` | the host's other git: list pushed branches (isolated), the agent folder of a revision, the script a container pushes the base with |

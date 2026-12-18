# The base of a task

Part of [what the host trusts](what-the-host-trusts.md).

The task image makes the base in the slot's work directory for each run, because `/work/bench-base` is shared by every task. The host builds its own repository from a tar of the tree once per (task, image, workdir) and reuses it under `$BENCH_HOME`. A one-shot container with no secret pushes adam's copy to the git server.

* **The marker's tree** is computed from `tree` itself in a repository of its own, with the host's git options. The clone's `HEAD^{tree}` tracks a submodule that `tree` holds as an empty directory (openlibrary, teleport).
* **Owners.** The task image's user (often root) writes the base; the harness reads it as uid 10001. The readers name `safe.directory` in a global file (`SAFE_DIRECTORY_LINES`). The git of a task image ignores `-c` and `GIT_CONFIG_COUNT` for a local clone and answers "Could not read from remote repository".

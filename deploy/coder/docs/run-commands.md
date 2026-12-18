# Where a run's commands run

By default every command runs in the coder's own pod (`RUN_ENVIRONMENT=local`). With run pods on, each run's commands run in a pod of its own.

**A repository's own environment is an image, not a build.** `use_repository_environment` runs commands in the image its `devcontainer.json` names, once the deployment allows the registry (`runPods.repositoryImages.allowedPrefixes`, empty by default). ADR 0052 removed the container engine: `DEVCONTAINER_RUNTIME` is ignored with a warning, and `podman` is exit 78.

**The `workspace` image.** A repository with no `devcontainer.json` can opt in with `.adam/environment.json`: `{"workspace": true}`. The deployment picks the image: set `runPods.workspaceImage` to one reference pinned by digest, `<name>@sha256:<64 hex>`. The chart refuses a tag and ships no digest; take it from the registry and run `cosign verify`.

The chart passes it as `RUN_POD_WORKSPACE_IMAGE` and admits exactly that reference for the `run` container alone. Another digest or tag, or an init container naming it, is refused. `allowedPrefixes` does not apply to it. Empty (default): nothing changes, and the coder refuses an opt-in naming the variable. `config.extraEnv` may not set the variable while the value is set.

Back to [the chart](../README.md).

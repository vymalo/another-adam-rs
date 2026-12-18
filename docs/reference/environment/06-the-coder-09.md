# The coder (9)

| Variable | Meaning | Default |
|---|---|---|
| `RUN_POD_REPOSITORY_IMAGES` | with `kubernetes`: the image prefixes a repository's `devcontainer.json` may name for its run pod (`use_repository_environment`, ADR 0052), separated by commas or spaces. Each ends with `/` (a registry path such as `ghcr.io/acme/`) or `:` (a tag such as `ghcr.io/acme/tool:`), so that a bare host cannot admit a look-alike; no `*` and no `${...}`. Empty: the tool is never offered and the run pods use the template's image | empty (chart: `runPods.repositoryImages.allowedPrefixes`) |
| `RUN_POD_WORKSPACE_IMAGE` | with `kubernetes`: the `workspace` image, pinned by digest as `<name>@sha256:<64 hex digits>` (a tag is refused at startup), that a repository gets as its dev container when it opted in (`.adam/environment.json`, `{"workspace": true}`) and has no `devcontainer.json`. The deployment's own value: not matched against `RUN_POD_REPOSITORY_IMAGES`, but the admission policy must admit it. Empty: a repository that opted in is refused, naming this variable | empty (chart: `runPods.workspaceImage`) |

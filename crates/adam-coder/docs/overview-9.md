# Overview (9)

A repository with no `devcontainer.json` may opt in to the deployment's default dev container (ADR 0052 slice 7b). Its
`.adam/environment.json` holds `{"workspace": true}`, and `use_repository_environment` then runs the `workspace` image the
deployment pins by digest (`RUN_POD_WORKSPACE_IMAGE`, `Environment::workspace_image`), with no command and no variable. The
repository's own `devcontainer.json` always wins. With no opt-in nothing changes. An opt-in on a deployment that pins no
image is refused, naming the variable; a value that is not `<name>@sha256:<64 hex digits>` is a startup error (exit 78).

The file's `containerEnv` and `remoteEnv` become variables of the run pod (`Environment::set_variables`). A repository may add
variables and may never replace one. `ToolEnv::reserved_variables` lists the names it may not set. They are the pod template's
own, what the run environment reserves (`adam_workspace::DENIED_ENV` and `LD_*`), the secrets the checks hide
(`HIDDEN_FROM_CHECKS`), and what the coder's children need (`NEVER_HIDDEN` and `LC_*`). One collision refuses the whole set,
names the variable, and touches nothing. No value reaches a result, a log or an error: the result lists the names.

# Upgrade an App deployment: notes

Part of [upgrade an App deployment](upgrade-an-app-deployment.md).

A failing render is the point: with GitOps the sync fails and **the running pods stay**.

* The chart sets `ALLOW_COMMANDS_NEXT_TO_SECRETS` itself; in `config.extraEnv` it is refused.
* A new image under an **older chart** has no value to set and crash-loops: set the variable in `config.extraEnv`
  first, or move the chart first.
* Under the [operator](https://github.com/vymalo/another-agentic-platform/blob/main/deploy/operator/README.md), an
  `AgentConfig` with `github.app` and no run pods needs `spec.extraEnv.ALLOW_COMMANDS_NEXT_TO_SECRETS: "true"` first.
* A key given **inline** (`GITHUB_APP_PRIVATE_KEY`) is not refused; the chart never uses it.
* An affected pod logs `refusing to start with the GitHub App's private key in a file`.

# Deploy the coder: values for GitHub and access

Part of [deploy the coder](../deploy-the-coder.md). The chart README has every value.

| Value | Decision |
|---|---|
| `config.allowedRepoHosts`, `config.githubApiUrl` | hosts the token may go to; GitHub Enterprise: add the host and `https://<host>/api/v3` |
| `github.createRepoOwners` | owners the coder may create repositories for; empty: the App's accounts, and nothing for a token. The person agrees first, unless on tier `bypass` |
| `accessTiers.max` | highest tier a person may pick: `plan`, `edits`, `auto` (default) or opt-in `bypass`. [Access tiers](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/deploy/coder/README.md#the-access-tiers) |
| `runPods.enabled` | production runs commands in run pods: [example values](../../../deploy/coder/examples/production.values.yaml) |
| `runPods.allowCommandsNextToSecrets` | `false` (default). `true` accepts that a command can read the App's key file |

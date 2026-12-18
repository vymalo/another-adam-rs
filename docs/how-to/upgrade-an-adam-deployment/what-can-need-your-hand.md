# Upgrade a deployment: what can need your hand

Part of [upgrade an adam deployment](../upgrade-an-adam-deployment.md). Do these before you move `image.tag`.

| Your release | Do |
|---|---|
| `github.auth: app` without `runPods.enabled` | turn run pods on, or accept the risk: [upgrade an App deployment](../deploy-the-coder/upgrade-an-app-deployment.md). |
| `DEVCONTAINER_RUNTIME=podman` in `config.extraEnv` | remove it and `CONTAINER_HOST` (else exit 78; [details](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/how-to/deploy-the-coder.md#upgrading-from-the-devcontainer-variables)) |
| run pods on | the coder rolls once: run pods older than the egress proxy have no way out until the idle sweep: [the egress proxy](../egress-and-run-pod-network/upgrading.md) |
| run pods, from an old chart that gave them the model key | move the pod template and coder pin together ([sandbox](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/deploy/coder/README.md#the-git-sandbox)) |
| a release installed with chart 0.4.x or earlier | [delete the StatefulSet once](../deploy-the-coder/install-and-verify.md#install) |
| the expand release of the run-state change (ADR 0055) | a deploy boundary, not a plain upgrade: [the contract release](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/how-to/deploy-the-coder.md#the-contract-release-a-one-time-window) |

Delete `config.opencodeModel` (no effect). More: [signing, split topology and the settings file](what-can-need-your-hand-more.md).

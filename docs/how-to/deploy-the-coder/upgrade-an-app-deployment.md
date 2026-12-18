# Upgrade an App deployment

Part of [deploy the coder](../deploy-the-coder.md).

**A breaking change** (ADR 0036 decision 6). Take `github.auth: app` with `runPods.enabled: false`. Commands then run in the coder's container, where one can read the App's key and act as the App at **any tier, `plan` included**. The coder now **refuses to start** (exit 78) and the chart **refuses to render**.

| Your release | After the upgrade |
|---|---|
| `github.auth: token` | nothing changes |
| App and `runPods.enabled: true` | nothing changes: pods have no key |
| `config.role: control-plane`, or the front of `split` | nothing changes: no commands, no key |
| App and `runPods.enabled: false` | **`helm template` fails** and names the values below |

Choose one, in the same change that moves `image.tag`:

1. **Turn on run pods** (safe): `runPods.enabled: true`. It needs Kubernetes 1.37+ and the right to make a
   `PriorityClass`, a `ValidatingAdmissionPolicy` and its binding. See the
   [chart](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/deploy/coder/README.md#run-pods) and
   [production values](../../../deploy/coder/examples/production.values.yaml).
2. **Accept the risk for now**: `runPods.allowCommandsNextToSecrets: true`. The coder starts and warns at every
   start. Grant the App only permissions you can live with
   ([tiers](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/deploy/coder/README.md#what-the-github-app-must-be-granted)).

More: [notes on the upgrade](upgrade-an-app-deployment-notes.md).

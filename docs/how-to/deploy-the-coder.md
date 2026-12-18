# Deploy the coder

The coder is one image, `ghcr.io/vymalo/another-adam-rs/coder` deployed by the Helm
chart in [`deploy/coder`](../../deploy/coder/README.md). It is reachable **only inside the cluster**: the
orchestrator calls A2A on the Service with a bearer token. There is no Ingress. How the chart reaches the cluster
after merge is outside this repository (*unverified* here).

![The coder's pod, its Service and what it talks to](deploy-the-coder/topology.svg)

`topology: split` runs a stateless front (`ROLE=control-plane`, no volume, `front.replicas`) that the Service
selects, and a worker StatefulSet (`ROLE=worker`, `/healthz` only).

* [Prerequisites](deploy-the-coder/prerequisites.md) and [secrets](deploy-the-coder/secrets.md)
* [Install and verify](deploy-the-coder/install-and-verify.md)
* Values: [topology and storage](deploy-the-coder/values-placement.md),
  [GitHub and access](deploy-the-coder/values-github.md),
  [MCP, A2A and hooks](deploy-the-coder/values-extras.md),
  [model auth](deploy-the-coder/values-model-auth.md),
  [model tuning](deploy-the-coder/values-model-tuning.md),
  [limits](deploy-the-coder/values-limits.md)
* [Upgrade an App deployment](deploy-the-coder/upgrade-an-app-deployment.md)
* [Back up the database](back-up-the-coder-database.md)

Older sections (run pods, the image, known risks) are in [the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/how-to/deploy-the-coder.md).


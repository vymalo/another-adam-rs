# Deploy the coder: values for topology and storage

Part of [deploy the coder](../deploy-the-coder.md). The chart README has every value.

| Value | Decision |
|---|---|
| `config.publicUrl` | the URL clients reach (in the agent card); empty: the in-cluster Service URL |
| `topology` | `combined` (default) or `split`. The Service selector moves to the front once it exists: switch at a quiet moment |
| `replicaCount`, `workspace.placement` | more than one worker **needs** a placement (`isolated`, `affinity`, `shared`; [why](../../reference/workspace-and-environments.md#placement-which-worker-holds-a-runs-files)). Switching between a per-pod and a shared volume needs `kubectl delete statefulset <release>-coder --cascade=orphan` first |
| `github.auth`, `github.app.*` | `token`, or `app` with one of `installationId` or `owners`. **An App needs `runPods.enabled: true`**, or `runPods.allowCommandsNextToSecrets: true`: [upgrade](upgrade-an-app-deployment.md) |
| `database.*` | CloudNativePG `Cluster` (default) or `existingSecret` |

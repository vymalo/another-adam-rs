# Objects the chart renders

| Object | What |
|---|---|
| `StatefulSet` | `replicaCount` replicas (default 1; the worker with `split`), `podManagementPolicy: Parallel` (no ordinal owns anything). `work` at `/work`: a PVC per pod on `longhorn`, or one shared claim. uid/gid 10001. |
| `PersistentVolumeClaim` | only with `workspace.placement` `shared` or `affinity` and no `existingClaim`: `<release>-coder-work`, ReadWriteMany, kept on uninstall |
| `Deployment` | `split` only: `<release>-coder-front`, `ROLE=control-plane`, no volume, `front.replicas` |
| `PodDisruptionBudget` | `split` with `front.replicas` above 1: `minAvailable: 1` |
| `Service` | ClusterIP only. **No Ingress**: the orchestrator reaches it in-cluster over A2A with a bearer token |
| `NetworkPolicy` | `split` only: ingress from the namespace `another-agentic-system`; egress open |
| `Cluster` (CNPG) | `database.enabled` (default): `DATABASE_URL` is the `uri` key of the `<release>-db-app` Secret. Disabled: it comes from `database.existingSecret` |
| `ExternalSecret` | `ssegning-aws` / `prod/meta/test-app`; see `externalSecrets.properties` |

With `runPods.enabled`, worker roles also get:

- a `ConfigMap`, `ServiceAccount`, `Role`, `RoleBinding`, `PriorityClass`, `ResourceQuota`, a `ValidatingAdmissionPolicy` + binding and a second `NetworkPolicy`;
- the egress proxy, with its own `Deployment`, `Service`, `PodDisruptionBudget`, `ServiceAccount`, `ConfigMap` and `NetworkPolicy`.

Back to [the chart](../README.md). See [config maps](config-maps.md); worker roles also get the GitHub MCP sidecar.

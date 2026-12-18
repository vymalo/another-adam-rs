# Deploy the coder: prerequisites and secrets

Part of [deploy the coder](../deploy-the-coder.md).

| You need | Why |
|---|---|
| Helm 4.3.2+ | the chart is Helm 4 only (ADR 0080) |
| Kubernetes 1.37+ | the chart's floor (ADR 0080): native sidecars, and run pods use a `ValidatingAdmissionPolicy` |
| CloudNativePG, **or** your own Postgres | the run store; `database.enabled: false` + `database.existingSecret.name` for your own |
| External Secrets (`external-secrets.io/v1`) | the secrets below; the defaults name one owner's `secretStoreRef` and `key`: override them |
| a StorageClass | the PVC at `/work` (ReadWriteMany for `shared` or `affinity` placement) |
| an OpenAI-compatible gateway | `config.modelBaseUrl` with its `/v1`; or an injector in front (`config.modelAuth: injector`, ADR 0067) |
| a GitHub token or App | to push and open pull requests |

Secrets: [next page](secrets.md).

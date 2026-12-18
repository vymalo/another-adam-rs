# Deploy the coder: install and verify

Part of [deploy the coder](../deploy-the-coder.md).

## Install

```sh
helm lint deploy/coder
helm template coder deploy/coder --namespace another-agentic-system     # read what it creates
sh deploy/coder/tests/render-check.sh                                   # the guarantees, on the render
helm upgrade --install coder deploy/coder --namespace another-agentic-system -f my-values.yaml
```

CI bumps `image.tag` on every green build of `main` (`sha-<7>`). Do not edit it by hand.

Upgrading from chart 0.4.x or earlier: `podManagementPolicy` is immutable, so first run
`kubectl delete statefulset <release>-coder --cascade=orphan`. Render-time guards
(`templates/_validate.tpl`) stop a bad combination at `helm template`, not at rollout.

## Verify

* Pods are `Ready` (probes hit `/healthz`; the GitHub MCP sidecar starts first).
* `GET <PUBLIC_URL>.well-known/agent-card.json`, Swagger UI and the OpenAPI document are public. Any other route
  without a bearer token is `401`.
* No Ingress: `kubectl -n another-agentic-system port-forward svc/coder 8080:8080`, open
  `http://127.0.0.1:8080/docs`, **Authorize**, **Try it out**.
* Send a task as in [Run it locally](../run-locally/send-the-coder-a-task.md).
* Exit **78**: a configuration problem; the log names the variable. Exit **69**: Postgres is not reachable.
* A missing `ExternalSecret` property leaves pods in `CreateContainerConfigError`.

Shutdown gets 120 seconds. On SIGTERM workers finish their steps; a step cut by SIGKILL is taken over when its
lease expires.

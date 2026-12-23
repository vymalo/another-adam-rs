# The coder (8)

## Where a run's processes run (`ADAM_PROFILE=coder`)

| Variable | Meaning | Default |
|---|---|---|
| `RUN_ENVIRONMENT` | `local` (this container: on a desktop, the person's own work sandbox) or `kubernetes` (a pod for each run). With a GitHub App key file, `local` needs `ALLOW_COMMANDS_NEXT_TO_SECRETS=true` (above) | `local` |
| `RUN_POD_TEMPLATE_FILE` | with `kubernetes`: the Pod every run pod is made from (the chart's ConfigMap). Its run container's `resources.requests` are also the shape a command's time is weighted by in the task's `sandbox` usage (ADR 0043); a request or a limit that is not a Kubernetes quantity stops the start. Its `resources.limits` are what the card declares ([sandbox on the card](../../../crates/adam-a2a/docs/sandbox-declaration.md)) | required |
| `RUN_POD_NAMESPACE` | the namespace of run pods | the ServiceAccount's namespace |
| `RUN_POD_INSTANCE` | the release's `app.kubernetes.io/instance`, which finds this deployment's pods | required |
| `RUN_POD_CONTAINER` | the template container commands run in | `run` |
| `RUN_POD_EXEC_BINARY` | the program that runs a command in a pod | `adam-kube-exec` |
| `RUN_POD_READY_TIMEOUT_SECS` | how long a pod may take to be ready | `300` (chart: `600`) |
| `RUN_POD_IDLE_SECS` | idle time before a pod is deleted; `0` keeps it until the run ends | `900` |
| `RUN_POD_WAIT_SECS` | how long a run retries for a pod the cluster cannot give now | `600` (chart: `1020`) |

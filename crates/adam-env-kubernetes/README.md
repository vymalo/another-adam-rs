# adam-env-kubernetes

A run's processes in a Kubernetes pod of its own: the cluster-backed
[`Environment`](../adam-workspace/README.md#where-a-runs-processes-run-the-environment-port) of
`adam-workspace`. The decision and lifecycle are ADR 0019; what a pod sees of the volume is ADR 0041 (proposed).

![The coder keeps files, git and credentials and sends each command through pods/exec to the run's pod, which mounts the same paths and holds no secret.](docs/split.svg)

It implements the `Environment` port (the other is `Local`) and talks to the API server through `kube`.
The coder composes it with `RUN_ENVIRONMENT=kubernetes`.

- Commands go through the run's `EnvSession`. Files, paths and git stay in the coder. **A path means the same in the pod**, because the pod mounts the
  parts of the workspace volume it needs at the same paths.
- **A run pod sees only its own run.** **No GitHub credential, database URL or bearer token is ever in a run pod.**

```rust,ignore
let template = PodTemplate::from_file("/etc/adam/run-pod/pod.yaml".as_ref(), "run", "/work".as_ref())?;
let environment = KubeEnvironment::connect(Settings::new("coder", "coder", "coder-0"), template).await?;
environment.spawn_reaper();
```

| Page | Covers |
|---|---|
| [API](docs/api.md), [settings](docs/settings-and-helpers.md) | types and what each does |
| [Processes](docs/processes.md), [teardown](docs/teardown.md) | `prepare`, `kill`, `release`, idle reaping |
| [Repository variables](docs/repository-variables.md) | `containerEnv`, `remoteEnv` |
| [CPU guard](docs/cpu-guard.md) | draft mining detection |

With `PERSON_MODE` on, a pod mounts only its own person's mirrors (`git/p-<label>/...`).
Test: `deploy/coder/tests/kind-person-mirrors.sh`.

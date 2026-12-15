# adam-env-kubernetes

A run's processes in a Kubernetes pod of its own: the cluster-backed
[`Environment`](../adam-workspace/README.md#where-a-runs-processes-run-the-environment-port) of `adam-workspace`.
The decision, the facts it rests on, and the lifecycle of a run pod are
ADR 0019; what a run pod can see of the
volume is ADR 0041 (proposed).

## Where it sits

An **implementation** of the `Environment` port, swapped at build time (a binary composes it, no plugin). It is the
only one that makes anything: the other is `Local`, the caller's own container (ADR 0052 removed the third,
`adam-devcontainer`). It depends on `adam-workspace` for the port and on
`kube` for the cluster: it speaks to the API server itself and runs no command to do it. The coder composes it when
`RUN_ENVIRONMENT=kubernetes` (see [its README](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/bin/adam-coder/README.md#a-pod-of-its-own-for-each-run)); the default is the
coder's own container, so nothing changes for a deployment that does not opt in.

A run's commands (`run_command`, `run`, `run_checks` and everything they start) go through the run's `EnvSession`: the
coder `prepare`s a command and spawns it. The files, the paths and all git work stay in the coder, which holds the credentials;
**a path means the same in the pod as in the coder**, because the pod mounts the parts of the coder's workspace volume it needs at the same paths.
**A run pod sees only its own run** ([below](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-env-kubernetes/README.md#what-a-run-pod-mounts)). **No GitHub credential, database URL or bearer token is ever in a run pod.**

**The session says what its pod reserves**: `EnvSession::sandbox_shape()` is the template's requests, which the coder weights each
command's time by when it reports the run's sandbox usage (ADR 0043). This crate
only says the shape; the coder spawns the commands and times them.

## API at a glance

| Item | What |
|---|---|
| `KubeEnvironment` | the `Environment`: `connect(Settings, PodTemplate)` (the cluster this process runs in, or `KUBECONFIG`'s), `new(Client, Settings, PodTemplate)`, `reap_idle()` (one sweep of idle pods), `reap_loop()` and `spawn_reaper()` (the sweep, for as long as the runtime lives), `pod_name(run)`. `set_image(run, image)` records the image a run chose (`use_repository_environment`, ADR 0052; `None` is back to the deployment's), and the next `ensure` makes the pod again when the pod that is there runs another one, when no command runs in it; `repository_image_prefixes()` is `Some(Settings::repository_images)`; `workspace_image()` is `Settings::workspace_image`. a session's `image_digest()` is the `sha256:` digest in the `imageID` of the run container's status when the pod is ready (any form the runtime writes; `None` when it is absent or not a 64-digit lower-case hexadecimal digest, never guessed); `seal(workspace)` ([below](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-env-kubernetes/README.md#seal)) deletes a pod that lacks a mount the workspace needs now, when nothing runs in it, and never makes one |
| `PodTemplate` | the deployment's pod: `from_file(path, container, workspace_root)` or `parse(text, source, container, workspace_root)` (a Pod, or a bare PodSpec, in YAML or JSON), checked at startup, which includes finding the one mount of the workspace volume at `workspace_root` (the coder's `WORKSPACE_ROOT`, or the worker's folder under it); `mounts_for(&RunWorkspace)` (the mounts the run's workspace needs now); `render(run, name, Placement, &WorkspaceMounts, image)` fills in the name, namespace, labels and annotations, replaces that one mount by the mounts, and, when `image` is `Some`, sets the run container's image and the `adam.vymalo.com/repository-image` annotation, and nothing else; `image()`, `workspace_path()` `sandbox_shape()` is the run container's **requests** as an `adam_workspace::SandboxShape` (`cpu_millis`, `memory_bytes`; a resource with a limit and no request takes its limit, as Kubernetes does at admission; one with neither is `None`), parsed at startup by a small exact quantity reader (`250m`, `1.5`, `512Mi`, `2Gi`, `1G`, `129e6`; a fraction rounds up as Kubernetes does) |
| `WorkspaceMounts`, `Mount`, `SlotMount`, `WorktreeDirs` | what a run pod mounts of the workspace volume ([below](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-env-kubernetes/README.md#what-a-run-pod-mounts)): `plan(base, run_dir, &[SlotMount { path, generation, read_only }], &[WorktreeDirs { mirror, admin, generation, read_only }])` (pure; a slot is a direct child of `run_dir`), `iter()` (a `Mount` has `path()`, `sub_path()`, `read_only()`, `generation()`), `encode()` (the annotation's value), `missing_from(recorded)`. `plan` took the slots as a new third argument when each slot became a mount of its own. **`read_only` on both is new**: a reference (`Slot::writable()` is false) is mounted `ro`, and so is its directory in the mirror, whole (a write from the pod is `EROFS`); the line of the annotation says `ro <path>`, so a pod made when the slot was writable is made again. A struct literal of either type needs the field |
| `Settings` | the namespace, the release's instance label, the worker, the container the commands run in (`run`), the exec client program, where `adam-exec` and the tools are in the pod, the time to be ready, the idle timeout, the sweep interval, the environment `adam-kube-exec` is started with, the image prefixes a repository may name (`RUN_POD_REPOSITORY_IMAGES`, empty: none), and the `workspace` image the deployment pins by digest (`RUN_POD_WORKSPACE_IMAGE`, `None`: none); `Settings::new(namespace, instance, worker)` has the defaults |
| `cpu`, `guard`, `sweep` | the CPU guard (draft, mining detection; off unless `Settings::cpu_guard` is `Some(GuardSettings { thresholds, action })`, the coder's `RUN_POD_CPU_GUARD*`). `KubeEnvironment::guard_sweep()` is one look at every ready pod of this worker (`guard_loop()` and `spawn_guard()` repeat it every `sample`): the pod's CPU from the `CpuSource` over its budget, the pod asked `adam-exec active-fg` (else `active`) only when the CPU is high, an unreadable pod counted as busy, the run's last use of the pod (`touch`) as its last tool call, so a `bg-` command alone is activity only inside `quiet`. R1 flags (`run_pod_flagged`) or, with `GuardAction::Stop` and a stopper, **cancels the run first** through `RunStopper::stop(run, "cpu_guard")` (the coder's is `Runtime::cancel`), then deletes the pod; `ensure` of that run is `EnvError::Refused` from then on and `seal` makes nothing, until `release`. A cancel or a delete that failed is tried again at the next sweep. The log carries numbers, the service, namespace and pod names and the 12-hex run hash, never the run id, a command, a path or a secret; counters `adam.run_pod.cpu_guard.{flags,samples,stops}` ([`adam-otel`'s catalogue](../adam-otel/README.md)). With the guard off no request is made. The first two slices:  `CpuSource` (`name()`, `usage(pod) -> Result<Option<CpuSample>, CpuError>`) is the port that says what a run pod used, read from **outside** the pod; `MetricsApiSource::new(Client, namespace, container)` reads `metrics.k8s.io/v1beta1` `PodMetrics` (needs metrics-server; `404` and a container with no entry are `Ok(None)`; any other failure, a timeout included, is `CpuError::Unavailable`, which is transient). `CpuBudget::of(&Pod, container)` is the container's CPU limit, else its request (`None` with neither), and `fraction(&sample)` divides by it. `cpu::testkit` (feature `test-util`) has `FakeCpuSource`, `Scripted` and `conformance(&source)`, the suite the fake and the adapter both pass. `guard::PodWindow::judge(Observation, &Thresholds, now) -> Verdict` is the pure rule: **R1** flags a pod whose CPU is at or above `high_fraction` with no tool activity for `quiet`, once that has held for `sustained` with no gap in the samples; **R2** (off unless `warn` is set) only warns, with or without tool activity. Warm-up samples are ignored; unreadable metrics are `Unknown` and never a flag. `Thresholds::check()` holds the bounds |
| `Invocation` | the command line of `adam-kube-exec`: `to_args()`, `parse(args)`, `remote_argv()` (the command run in the pod); `Mode::{Run, Shell}`, `UsageError` |
| `names` | `pod_name(run)` (`adam-run-<12 hex of the sha256 of the run id>`), `run_hash`, `selector(instance)` and the label and annotation keys (`MANAGED_BY_LABEL`, `INSTANCE_LABEL`, `RUN_LABEL`, `RUN_ID_ANNOTATION`, `WORKER_ANNOTATION`, `MOUNTS_ANNOTATION`, `REPOSITORY_IMAGE_ANNOTATION`) |
| `install_crypto_provider()` | names rustls' process default provider (aws-lc-rs) unless one is named: `kube` builds its TLS configuration with the default, and rustls panics rather than guess when a binary's tree enables two providers, which the coder's does (sqlx's rustls enables `ring`). `KubeEnvironment::connect` and `adam-kube-exec` call it; a caller that makes its own `kube::Client` calls it first. Idempotent. Proved in a tree that has both by a test in the coder (`tests/environment.rs`) |
| `exec` | what `pods/exec` gives: `stream(..)` joins a command's stdin, stdout and stderr to the caller's, `exit_status(&Status)` reads the exit code, `stdin_is_null()` |

```rust,ignore
use adam_env_kubernetes::{KubeEnvironment, PodTemplate, Settings};
use adam_workspace::Environment;

let template = PodTemplate::from_file("/etc/adam/run-pod/pod.yaml".as_ref(), "run", "/work".as_ref())?;
let settings = Settings::new("coder", "coder", "coder-0");
let environment = KubeEnvironment::connect(settings, template).await?;
environment.spawn_reaper();
// environment.ensure(&run_workspace, &progress).await? gives the session of the run.
```

## A mirror for each person

With `PERSON_MODE` on, a slot's mirror is the person's, `git/p-<label>/<host>/<owner>/<repo>.git`
([`adam-workspace`](../adam-workspace/README.md#a-mirror-for-each-person)). The mounts follow the path of the slot's own mirror.
A pod therefore mounts that mirror and the worktree directories of its own slots, and nothing under another person's
`git/p-<label>/`. No mount comes from a repository's address.
Test: `a_pod_mounts_the_mirror_of_its_own_person_and_nothing_of_another`. The chart mounts the volume whole and the coder
narrows that mount with these `subPath`s, so the chart needs no change for a person. On a cluster, the test
`person_mirrors_against_a_real_cluster` (`tests/cluster.rs`, run by `deploy/coder/tests/kind-person-mirrors.sh`) makes the pods of two
people on one repository and lists what each sees.

## Processes

`prepare(spec)` returns a `PreparedCommand` whose program is `adam-kube-exec` (`Settings::exec_client`) with the arguments
`Invocation::to_args` makes: `--namespace`, `--pod`, `--container`, `--adam-exec`, one `--env NAME=VALUE` for each variable of
the spec that is not hidden (and `GIT_CONFIG_*` for `safe.directory`), one `--unset NAME` for each name the spec hides, the
mode (`run` for an argv, `shell` for a command line), the exec id, the working directory and the words of the command, each
with the `:` in front that `adam-exec` removes. Every word is its own argument all the way to `adam-exec`; nothing is quoted
and no shell reads it, except in `shell` mode. The program starts with an empty environment (`env_clear`) and only the
variables of `Settings::client_env` (`KUBERNETES_SERVICE_HOST`, `KUBERNETES_SERVICE_PORT`, `KUBECONFIG`, `HOME`, `PATH` of the
coder's, those that are set), so none of the coder's secrets reaches the client. A `cwd` outside the run's workspace, an
empty argv, a non-UTF-8 word and a variable name that is not one are `EnvError::Refused`.

`kill(exec)` runs `adam-exec kill <id>` in the pod (the process, its descendants and its process group); it never fails, what
it cannot do is logged. Closing the exec client does not stop a command in the pod, so the caller kills the client **and**
calls this.

## Teardown, and the idle timeout

`release(run)` deletes the pod (with a two second grace period: the quota counts a pod until it is gone) and is idempotent: a
run with no pod is not an error. `held_runs()` lists the pods of this release by label
(`app.kubernetes.io/managed-by=adam-agent,app.kubernetes.io/instance=<release>`) and returns the run ids from the annotation,
which is what the coder's janitor sweeps at startup and every `WORKSPACE_SWEEP_SECS`.

A pod that **no command used for `Settings::idle`** (900 seconds) is deleted by `reap_idle`, which `spawn_reaper` runs every
`Settings::reap_every`, and the next `ensure` makes another: the files are on the volume. The clock is this process's (every
`ensure`, `prepare` and `kill` of the run restarts it; a pod this process has not seen yet starts its clock when it is first
seen), the sweep only looks at pods whose `adam.vymalo.com/worker` annotation is this worker, and a pod is asked, with
`adam-exec active`, whether a command is still alive in it (a long build, or a command that outlives its call, a development server) before it is deleted: a busy pod restarts
its clock. A pod that cannot be asked stays for the next sweep. `None` never sweeps.

The session of a pod says the pod's UID (`EnvSession::instance`). The coder reads it to learn that the sweep made the pod
again, and runs the repository's lifecycle commands in it once more (ADR 0052).

A repository's variables (`containerEnv` and `remoteEnv`, ADR 0052) are added to the `env` of the run container, after the
template's own, when the pod is made. `Environment::set_variables` refuses the whole set when a name collides, ignoring case.
A name collides when the template has it or the run environment reserves it. It also collides when the coder sets it for each
command (`GIT_CONFIG_*`, and the two names `adam-exec` reads). It also refuses any set when the template takes variables from
a ConfigMap (`envFrom`), because its names are the cluster's. The pod records the names in the `adam.vymalo.com/repository-env`
annotation and a digest of names and values in `adam.vymalo.com/repository-env-digest`. No annotation holds a value, so
`ensure` makes the pod again when the digest differs from the run's choice, and `kubectl describe` shows names only. The
image annotation holds the image itself, because an image is not a secret. A restarted coder adopts the pod it finds and
knows no values at first. At the run's next tool call it reads its setup record. It then tells the environment the image and the
variables again, from the repository's file, which must have the recorded digest. A pod it makes later then has them. The
record is in the run's notes, not on the pod, so the chart needs no `patch` of pods.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-env-kubernetes/README.md):

- [What `ensure` does](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-env-kubernetes/README.md#what-ensure-does)
- [The template](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-env-kubernetes/README.md#the-template)
- [What a run pod mounts](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-env-kubernetes/README.md#what-a-run-pod-mounts)
- [`adam-kube-exec`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-env-kubernetes/README.md#adam-kube-exec)
- [Errors](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-env-kubernetes/README.md#errors)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-env-kubernetes/README.md#tests)

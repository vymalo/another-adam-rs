# adam-env-kubernetes

A run's processes in a Kubernetes pod of its own: the cluster-backed
[`Environment`](../adam-workspace/README.md#where-a-runs-processes-run-the-environment-port) of `adam-workspace`.
The decision, the facts it rests on, and the lifecycle of a run pod are
[ADR 0019](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0019-a-runs-processes-in-a-pod-of-their-own.md); what a run pod can see of the
volume is [ADR 0041](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0041-a-run-pod-sees-only-its-own-run.md) (proposed).

## Where it sits

An **implementation** of the `Environment` port, swapped at build time (a binary composes it, no plugin). It is the
only one that makes anything: the other is `Local`, the caller's own container (ADR 0052 removed the third,
`adam-devcontainer`). It depends on `adam-workspace` for the port and on
`kube` for the cluster: it speaks to the API server itself and runs no command to do it. The coder composes it when
`RUN_ENVIRONMENT=kubernetes` (see [its README](../../bin/adam-coder/README.md#a-pod-of-its-own-for-each-run)); the default is the
coder's own container, so nothing changes for a deployment that does not opt in.

A run's commands (`run_command`, `run`, `run_checks` and everything they start) go through the run's `EnvSession`: the
coder `prepare`s a command and spawns it. The files, the paths and all git work stay in the coder, which holds the credentials;
**a path means the same in the pod as in the coder**, because the pod mounts the parts of the coder's workspace volume it needs at the same paths.
**A run pod sees only its own run** ([below](#what-a-run-pod-mounts)). **No GitHub credential, database URL or bearer token is ever in a run pod.**

**The session says what its pod reserves**: `EnvSession::sandbox_shape()` is the template's requests, which the coder weights each
command's time by when it reports the run's sandbox usage ([ADR 0043](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0043-sandbox-time-as-usage.md)). This crate
only says the shape; the coder spawns the commands and times them.

## API at a glance

| Item | What |
|---|---|
| `KubeEnvironment` | the `Environment`: `connect(Settings, PodTemplate)` (the cluster this process runs in, or `KUBECONFIG`'s), `new(Client, Settings, PodTemplate)`, `reap_idle()` (one sweep of idle pods), `reap_loop()` and `spawn_reaper()` (the sweep, for as long as the runtime lives), `pod_name(run)`. `set_image(run, image)` records the image a run chose (`use_repository_environment`, ADR 0052; `None` is back to the deployment's), and the next `ensure` makes the pod again when the pod that is there runs another one, when no command runs in it; `repository_image_prefixes()` is `Some(Settings::repository_images)`. `seal(workspace)` ([below](#seal)) deletes a pod that lacks a mount the workspace needs now, when nothing runs in it, and never makes one |
| `PodTemplate` | the deployment's pod: `from_file(path, container, workspace_root)` or `parse(text, source, container, workspace_root)` (a Pod, or a bare PodSpec, in YAML or JSON), checked at startup, which includes finding the one mount of the workspace volume at `workspace_root` (the coder's `WORKSPACE_ROOT`, or the worker's folder under it); `mounts_for(&RunWorkspace)` (the mounts the run's workspace needs now); `render(run, name, Placement, &WorkspaceMounts, image)` fills in the name, namespace, labels and annotations, replaces that one mount by the mounts, and, when `image` is `Some`, sets the run container's image and the `adam.vymalo.com/repository-image` annotation, and nothing else; `image()`, `workspace_path()` `sandbox_shape()` is the run container's **requests** as an `adam_workspace::SandboxShape` (`cpu_millis`, `memory_bytes`; a resource with a limit and no request takes its limit, as Kubernetes does at admission; one with neither is `None`), parsed at startup by a small exact quantity reader (`250m`, `1.5`, `512Mi`, `2Gi`, `1G`, `129e6`; a fraction rounds up as Kubernetes does) |
| `WorkspaceMounts`, `Mount`, `SlotMount`, `WorktreeDirs` | what a run pod mounts of the workspace volume ([below](#what-a-run-pod-mounts)): `plan(base, run_dir, &[SlotMount { path, generation, read_only }], &[WorktreeDirs { mirror, admin, generation, read_only }])` (pure; a slot is a direct child of `run_dir`), `iter()` (a `Mount` has `path()`, `sub_path()`, `read_only()`, `generation()`), `encode()` (the annotation's value), `missing_from(recorded)`. `plan` took the slots as a new third argument when each slot became a mount of its own. **`read_only` on both is new**: a reference (`Slot::writable()` is false) is mounted `ro`, and so is its directory in the mirror, whole (a write from the pod is `EROFS`); the line of the annotation says `ro <path>`, so a pod made when the slot was writable is made again. A struct literal of either type needs the field |
| `Settings` | the namespace, the release's instance label, the worker, the container the commands run in (`run`), the exec client program, where `adam-exec` and the tools are in the pod, the time to be ready, the idle timeout, the sweep interval, the environment `adam-kube-exec` is started with, and the image prefixes a repository may name (`RUN_POD_REPOSITORY_IMAGES`, empty: none); `Settings::new(namespace, instance, worker)` has the defaults |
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

## What `ensure` does

It looks for the pod `adam-run-<hash>` of the run and makes it when it is not there, from the template, with the labels
`app.kubernetes.io/managed-by=adam-coder`, `app.kubernetes.io/instance=<release>` and `adam.vymalo.com/run=<hash>` and the
annotations `adam.vymalo.com/run-id` (the full id), `adam.vymalo.com/worker` and `adam.vymalo.com/workspace-mounts` (the mounts of the
workspace volume it was made with). A name that is another run's is refused. It then waits until the pod is `Running` and `Ready`,
watching the pod (`fieldSelector` on its name), polling only as a fallback when the watch is refused or closes, and reports one step (`run-pod`) while it waits and when it is done; a pod that is there and ready is reused with **no step**, so a command does not announce itself. It is single-flight per
run in a process (a lock), and across workers the pod's name is the lock: a create that answers "already exists" goes on with
the pod that is there. A dropped call leaves nothing a later call cannot use.

| What the cluster says | The result |
|---|---|
| the pod is ready | the session |
| 403 `exceeded quota` on create | `EnvError::Unavailable` (class `Transient`): the coder waits and tries again |
| 403 (RBAC), 422 or 400 (the admission policy, a bad object) on create | `EnvError::Refused` (class `Invalid`): the deployment is wrong |
| the API does not answer, a 5xx | `EnvError::Unavailable` |
| not ready in `ready_timeout`, and no node has room (`PodScheduled=False`) | the pod is deleted; `EnvError::Unavailable` |
| not ready in `ready_timeout`, and a container's image is refused or its configuration is wrong (`ErrImagePull`, `ImagePullBackOff`, `InvalidImageName`, `CreateContainerConfigError`, ...) | the pod is deleted; `EnvError::Build` with the reason |
| not ready in `ready_timeout`, only slow | `EnvError::Timeout { phase: "start" }`; the pod stays, the next `ensure` waits for it again |
| the pod ended (`Failed`, `Succeeded`: evicted) | it is deleted and made again |
| the run's workspace needs a mount the pod lacks (a slot added since, or a slot made again under the same name; a pod made before mounts were recorded) and no command runs in the pod (`adam-exec active-fg`: a command started with `ExecSpec::background`, id `bg-kp-...`, a development server, does not count) | the pod is deleted and made again, and a background command ends with it, with a step that says why; the files are on the volume |
| ... and a command runs in it, or it cannot be asked | `EnvError::Unavailable` (class `Transient`): the coder waits as it waits for a slot, and the pod is made again when the command ends |
| the run's directory is not below where the template mounts the volume | `EnvError::Refused`: `WORKSPACE_ROOT` and the template disagree |

## The template

The pod is the deployment's, not the code's: the image, the resources, the priority class, the security context, the volumes,
the variables from Secrets and the node affinity are in the file. The code adds the name, the namespace, the labels and
the annotations, and narrows the one mount of the workspace volume ([below](#what-a-run-pod-mounts)). The file is read and
checked at startup, so that a template that cannot work stops the coder and not a run: it may not set `metadata.name`,
`generateName` or owner references, nor the coder's labels and annotations; it must have the container the commands run in
(`RUN_POD_CONTAINER`, `run`); it must mount a volume in that container **once, whole and writable, at the workspace root or the
closest directory above it** (the mount the code replaces), and no other container may mount that volume; and it may not ask for
what the chart's admission policy refuses (`hostNetwork`, `hostPID`, `hostIPC`, a `hostPath` volume, a privileged container,
privilege escalation, a pinned `nodeName`, or an `automountServiceAccountToken` that is not `false`), and a request of the run container that is not a Kubernetes quantity (the cluster would refuse every pod, and the time of the commands is weighted by it). The chart renders it
(`runPods` in [`deploy/coder`](../../deploy/coder/README.md)); `src/template.rs` has the shape in its tests.

The commands run in the container named `run`, which must mount `/opt/adam/bin` read-only from an `emptyDir` that an init
container filled from the coder's image (`adam-exec` alone), and the workspace volume at the
workspace root. `adam-exec` is a file of **this crate** (`src/adam-exec.sh`, ADR 0052 moved it here with its
tests): `docker/coder/Dockerfile` copies it to `/opt/adam/bin/adam-exec`, and the chart's init container copies it
into the pod. **Breaking change of this crate:** `adam-exec.sh` and `tests/adam_exec.rs` are here now, and
`KubeEnvironment` no longer implements `Environment::rebuild` (the method is gone from the port; ADR 0052).

The template names **no Secret**: a run pod gets no model key and no agent binary
([ADR 0038](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0038-the-coder-drops-opencode-and-adam-acp-stays-a-library.md); `Settings::opencode` and
`Settings::model_key` are gone, a breaking change). **Breaking change of the template check:** a template that still names a Secret a
container could read (a `secretKeyRef`, an `envFrom` Secret, a Secret or projected-Secret volume, in a container or an init container) is a
configuration error at load (`EnvError::Config`, exit 78 in the coder), naming the container and the member, so that a template of an older
chart (the model key as `MODEL_API_KEY`) never runs under this coder. The image pull secrets (`spec.imagePullSecrets`) are not a Secret a container reads and are left to the
chart's admission policy, which admits only the names the chart renders.

## What a run pod mounts

The coder's volume holds every run's files. A run pod gets only these, each **at the path the coder has it at**
(`WorkspaceMounts`, from `PodTemplate::mounts_for`, which lists the run's slots and takes each worktree's directory in its mirror from **the coder's metadata**, `Worktree::git_dir`, never from the slot's `.git` file, which the run's commands can write and which could name another run's directory):

| Mount | Mode | Why |
|---|---|---|
| `<root>/workspaces/<run>` | read-write | the run's slots: its worktrees and scratch projects, also those added later |
| `<root>/workspaces/<run>/<slot>`, for each slot (a worktree or a scratch project) | read-write, on top of the run's directory | **the slot's directory is a mount point**: the pod cannot rename, move, remove or exchange it (`EBUSY`, *verified* with `git-in-run-pod.sh`), so the name the coder's `git` finds its work tree by cannot be swapped for a link to another run's slot |
| `<root>/git/<host>/<owner>/<repo>.git`, for each worktree slot | **read-only** | the objects, refs and configuration a worktree's `.git` file points into; the coder's own `git` reads this directory in every run's worktree, so no run may write it |
| `<mirror>/worktrees/<name>`, for each worktree slot | read-write, on top of the mirror | the worktree's own `HEAD` and `index`, which `git status` refreshes (`<name>` is the coder's record, `<run>+<slot>`: no other run's directory is called that) |
| `<mirror>/worktrees/<name>/HEAD`, `.../commondir`, `.../gitdir` and `.../logs` | **read-only**, on top of that | the branch the coder's `reset` and `commit` act on (`HEAD`: a run that wrote another run's branch there would have the coder reset it), what the coder's `git` follows out of the directory (`commondir`: git's reference store reads it even when `GIT_COMMON_DIR` is set), what ties the directory to its slot (`gitdir`), and the reflog it appends to (`logs/HEAD`, through a link: *verified*, git 2.43.0). A read-only bind mount of a file or a directory cannot be written, renamed over, replaced by a link or removed from the pod |
| `<root>/workspaces/<run>/<slot>` and `<mirror>/worktrees/<name>` of a **reference** | **read-only**, instead of the two read-write rows above | a reference is read and never written (`Slot::writable()` is false): the slot's directory and its own directory in the mirror are `ro`, so a write from the pod is `EROFS` (ADR 0044 slice 13; *unverified* on a cluster until the `kind` job asserts it) |

Nothing of `meta/`, of another run or of another repository's mirror. The legacy worktree of a run (outside the run's directory)
gets no mount, a slot whose git directory cannot be told is still a mount of its own (only its git mounts are left out), and a worktree whose directory in the mirror the coder cannot tell (a slot made before it was recorded, with none or several candidates in the mirror), or whose `HEAD`, `commondir`, `gitdir` or `logs` is not what git wrote (a link, a pipe, a missing file; a missing `logs` is made by the coder) gets no git mounts and a warning.
`ensure` makes the run's directory first (the coder owns the volume; the kubelet would make a missing `subPath` as root).

Git in the pod reads and refreshes its index (`status`, `log`, `diff`, `describe`, `rev-parse`, `grep`, `checkout -- file`);
whatever writes an object, a ref or the mirror's configuration fails (`add`, `commit`, `stash`, `reset`, `tag`,
`branch`, `config --local`), and so does moving `HEAD` (`switch --detach`), which appends to the read-only reflog: the coder commits. `deploy/coder/tests/git-in-run-pod.sh` proves it with real git and real mounts.
The mirror is shared by everyone who works on a repository, so the refs and `worktrees/` of the other runs of that repository
stay readable through it (ADR 0041, "Known limits").

The mounts of a pod are fixed when it is made. Its annotation `adam.vymalo.com/workspace-mounts` records them (`rw <path>` or
`ro <path>`, one per line), and `ensure` compares it with what the workspace needs: a slot added after the pod was made
needs a pod made again (see the table above), and a mount the pod has and no longer needs is left. The paths are in order, a
directory before what is mounted inside it.

A bind mount follows a **directory**, not its name. A slot whose directory was lost and added again has the same name and a new
directory, and so has the directory of its worktree in the mirror (`<run>+<slot>`): the pod's mounts would not follow, and git in
the pod would read a `HEAD` and an index that are not the coder's. So the lines of a slot, of its worktree's directory in the
mirror and of that directory's four read-only entries end in ` @<generation>` (`SlotMount::generation` from `Slot::generation`, and
`WorktreeDirs::generation` from `Worktree::git_dir_generation`: tokens the coder records in the slot's metadata each time it makes the
directory, `admin_gen` for a worktree and `dir_gen` for a scratch project, which is also new when another run's project is taken
over), and a changed generation makes the pod again, when no command runs in it. A slot made before generations were recorded has
none and its line is what it always was, so a pod made for it is not made again for nothing.

### A run's image

A run pod's run container runs the template's image unless the run chose another (`use_repository_environment`, ADR 0052).
`set_image(run, Some(image))` records the choice, `None` goes back; `ensure` compares it with the pod's
`adam.vymalo.com/repository-image` annotation (absent: the template's image), deletes a pod that runs another image when no
command runs in it, and makes it again from the template with the image. The annotation is the record while the pod exists: a coder that
restarts with nothing in memory reads the choice back from the pod, a pod another worker made is kept, and the idle sweep keeps
the choice in the coder's memory so the pod it makes next uses it. A coder restarted after the pod was swept starts again on the
template's image: the run's metadata record is not in this slice. The init containers keep the template's image (`adam-exec` is
copied from the coder's), and nothing else of the template moves: user, mounts, resources, network and runtime class are the
deployment's.

### `seal`

`ensure` compares the mounts, but the coder's file and git tools never call it, so a pod made before a slot was added would let
the run's commands rename the new slot's directory until the next command. The coder calls `Environment::seal` right after it adds a
slot (`prepare_workspace`, `start_scratch`, `publish_scratch`, a conversation's scratch projects taken over by a later task).
`seal` is a **provided** method of the trait with a default that does nothing, so it breaks no implementation. Here it takes the
run's lock, looks for the run's pod and, if the pod lacks a mount the workspace needs now, deletes it when no command runs in it
(`adam-exec active-fg`); the next `ensure` makes the new one. While a command runs, or when the pod cannot be asked, it answers
`EnvError::Unavailable` (the slot stays; the coder says so in the tool's result and the next command waits for the command to end).
It **never makes a pod**, and leaves alone a run with no pod, a pod that is going away or over, a pod that has every mount, and a pod
of another run.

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

## `adam-kube-exec`

The binary of this crate (`src/bin/adam-kube-exec.rs`, shipped in the coder's image) that a `PreparedCommand` names: it runs
`env [-u NAME]... [NAME=VALUE]... /opt/adam/bin/adam-exec run|shell <id> <cwd> :<word>...` in the run container with `pods/exec`,
copies its stdin to the command (unless its own stdin is `/dev/null`, in which case the command has none: a `cat` ends at once, as
it does locally), copies stdout and stderr back as they come, and **exits with the command's exit code**.

```text
adam-kube-exec --namespace NS --pod POD [--container NAME] [--adam-exec PATH]
               [--env NAME=VALUE]... [--unset NAME]... run|shell ID CWD :WORD...
```

It reaches the cluster as the coder's ServiceAccount does (`KUBERNETES_SERVICE_HOST` and the mounted token), or through
`KUBECONFIG`. The options come first and everything after the mode is positional, so a word such as `--version` is never
taken for an option; a command line that is wrong is refused before anything runs (`Invocation::parse`, tested for every
refusal). Exit codes: the command's own (a command killed by a signal has 128 plus the signal, as the container runtime
reports it); **64** a wrong command line; **69** the cluster could not run it or the connection ended before the command did;
129, 130, 143 when the client itself is hung up, interrupted or terminated (`BSD sysexits.h`' values, *unverified*, from memory).
Closing the client does not stop the command in the pod: the coder calls `kill`, which runs `adam-exec kill`.

Closing stdin ends the command's stdin through `v5.channel.k8s.io` stream close, which `kube` negotiates (*verified* by
reading `kube-client` 4.2.0); a cluster that does not speak it closes the whole stream instead and loses output. Kubernetes
1.30 or later is assumed (*unverified* here, the owner's cluster).

## Teardown, and the idle timeout

`release(run)` deletes the pod (with a two second grace period: the quota counts a pod until it is gone) and is idempotent: a
run with no pod is not an error. `held_runs()` lists the pods of this release by label
(`app.kubernetes.io/managed-by=adam-coder,app.kubernetes.io/instance=<release>`) and returns the run ids from the annotation,
which is what the coder's janitor sweeps at startup and every `WORKSPACE_SWEEP_SECS`.

A pod that **no command used for `Settings::idle`** (900 seconds) is deleted by `reap_idle`, which `spawn_reaper` runs every
`Settings::reap_every`, and the next `ensure` makes another: the files are on the volume. The clock is this process's (every
`ensure`, `prepare` and `kill` of the run restarts it; a pod this process has not seen yet starts its clock when it is first
seen), the sweep only looks at pods whose `adam.vymalo.com/worker` annotation is this worker, and a pod is asked, with
`adam-exec active`, whether a command is still alive in it (a long build, or a command that outlives its call, a development server) before it is deleted: a busy pod restarts
its clock. A pod that cannot be asked stays for the next sweep. `None` never sweeps.

## Errors

`EnvError` of `adam-workspace`, with its classes (`Unavailable`, `Lost` and `Timeout` are `Transient`; `Config`, `Refused` and
`Build` are `Invalid`; `Io` is `Internal`). A message names this layer and the cluster's own words (cut to 400 characters, on
one line); none carries a secret, and the API server never echoes one in a refusal.

## Tests

* **`adam-exec` itself** (`tests/adam_exec.rs`): the script is run by `sh` with a `/proc` and nothing else: the
  arguments of `run` and `shell`, the exit code, the working directory, `kill` of a tree and of a process group,
  a reused pid that is not touched, `active` and `active-fg`, and `chown` through the container's id map.
* **Unit tests, no cluster.** The environment is tested over a fake API server (`src/fake.rs`): a `tower-test` mock service
  behind a real `kube::Client`, which keeps pods in memory and answers `GET`, `POST`, `DELETE` and list with the answers a test
  turns on (a quota, an admission refusal, a pod that takes some watch events to be ready, one that never schedules, an image that
  cannot be pulled). Commands in a pod are another seam (`PodExec`) with a fake. They cover `ensure` (the pod, its labels, its
  steps, idempotency, concurrent calls, a create that races), the refusals above, `release`, `held_runs` (this release's pods
  only), the idle sweep (idle, busy, cannot be asked, another worker's, off), `prepare` and the quoting of the words, `kill`,
  and a pod spec that has no model key and no `opencode` (`a_run_pod_spec_has_no_model_key_and_no_opencode`); `sandbox_shape` (the template's requests, and the pod that was made reserves them); the mounts (a run with no worktree, one, several and a scratch project, the legacy worktree,
  a run that rewrites its `.git` to another run's directory, a slot whose directory in the mirror is ambiguous or absent, a directory whose `HEAD`, `commondir`, `gitdir` or `logs` is a link (no git mounts) and a missing `logs` (made), a workspace outside the volume, with real `git` worktrees), the pod made again for a worktree
  added later (no command running), waited for (a command running, or a pod that cannot be asked), left alone (nothing new, a
  spare mount) and replaced (no annotation or no slot lines; a slot, a worktree or a scratch project, made again under the same
  name; a scratch project from before generations is kept); `seal` (a stale idle pod deleted and none made, a pod with a command
  or that cannot be asked left with `Unavailable`, no pod, a pod with every mount, a pod that is not ready, a pod of another run,
  the cluster down); and the template's startup refusals (no mount at the workspace root, a `subPath`,
  read-only, no such volume, the volume mounted twice or by another container, a request that is not a quantity); the shape (the run
  container's requests, its limit where it has no request, never an init container's, a resource with neither absent), and the quantity reader in `src/quantity.rs`
  (CPU and memory forms, rounding up, what is not a quantity, what is too large to hold).
* **Tests that need a cluster** (`tests/cluster.rs`): one test, gated on **`ADAM_TEST_KUBECONFIG`**, that makes a pod from the
  chart's own template, runs commands in it through `adam-kube-exec` (both streams, the exit code, the working directory,
  variables, every word its own argument, stdin and `/dev/null`, 3 MB of output, what a spec hides, that the coder's secrets are
  not in the pod), kills a command (the client alone leaves it, `kill` stops it and ends the client), sweeps an idle pod and not
  a busy one, releases, and checks that the chart's admission policy refuses each of nineteen changes to the pod while accepting
  the unchanged one (among them a key of a Secret as a variable, a Secret as a volume and a Secret as `envFrom`: the policy allows no Secret a container can read),
  and (with `ADAM_TEST_KUBE_ISOLATION_MIRROR` and `_ADMIN`) that a run pod sees only its own run: on a volume seeded with two
  runs of one mirror, `meta/` and another mirror, the pod made as `ensure` makes it lists only its own directory and mirror,
  cannot read the other run's file or `meta/`, runs `git status` and `git log` in its worktree, cannot write the mirror's
  configuration, hooks, refs or objects, or commit, and cannot rename, move or remove its slot (`EBUSY`) while a directory of the
  run that is not a slot renames; and (with `ADAM_TEST_KUBE_QUOTA_PODS`) that the quota refuses one pod
  beyond its limit with `EnvError::Unavailable`; and, last, a framed conversation on stdin and stdout through `adam-kube-exec` with `cat` (a first message, a silence with stdin open, 20 s by default and 90 s in the kind script (`ADAM_TEST_STDIO_SILENCE_SECS`), a 64 KiB message, then EOF or a kill: `adam_workspace::testing_stdio`), which says whether a stdin held open for minutes over the WebSocket works and whether EOF reaches the command. The kubeconfig must be **the coder's ServiceAccount's**, or the policy tests nothing. Without the
  variable the test says it skipped; **with `ADAM_TEST_REQUIRE_KUBERNETES=1` it fails instead** (the `run-pods` job of CI sets
  it). The other variables (`ADAM_TEST_KUBE_TEMPLATE`, `ADAM_TEST_KUBE_NAMESPACE`, `ADAM_TEST_KUBE_INSTANCE`,
  `ADAM_TEST_KUBE_WORKER`, `ADAM_TEST_KUBE_ISOLATION_MIRROR`, `ADAM_TEST_KUBE_ISOLATION_ADMIN`) are in
  the header of the file, and the script that sets a `kind` cluster up and seeds the volume is
  [`deploy/coder/tests/kind-run-pods.sh`](../../deploy/coder/tests/kind-run-pods.sh). The isolation scenario and the nested
  read-only and read-write `subPath` mounts it relies on are *unverified* until CI has run that job. The cluster test does not exercise the
  `NetworkPolicy`; the script does, after it ([ADR 0042](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0042-run-pods-reach-the-internet-through-an-egress-proxy.md)): on
  kind's own network plugin, which enforces it, a run pod made from the chart's template reaches the internet only through the chart's egress
  proxy (`curl` and `npm view` succeed, a host that is not allowed is `403`, a direct connection and a connection to the API server or another
  pod are refused) and the script fails where a policy is not enforced (`ADAM_TEST_CNI_MAY_IGNORE_POLICIES=1` names a cluster known not to).
  *Unverified* until CI has run it.
* **Git under the pod's mounts, no cluster** ([`deploy/coder/tests/git-in-run-pod.sh`](../../deploy/coder/tests/git-in-run-pod.sh)): real
  git as uid 10001 in a private mount namespace with the pod's mounts as bind mounts (each slot too); what works, what is refused and
  what is not there; that `mv`, `rmdir` and an exchange of a slot fail with `EBUSY` while a sibling that is not a slot renames, is
  replaced and is exchanged (the control), and that the slot keeps its inode. Needs root, `unshare` and `setpriv`; `ADAM_TEST_REQUIRE_MOUNTS=1` (CI) makes it fail instead of skip.
* `ADAM_TEST_REQUIRE_DB=1`, which CI sets for the database suites, does **not** turn this test on: a runner without a cluster
  would fail every other job.


**A command that outlives its call** (`ExecSpec::background`): its id is `bg-kp-<epoch>-<n>`. `adam-exec active` counts it, so the idle sweep spares the pod; `adam-exec active-fg` does not, so it never keeps the pod from being made again for a new slot (the server ends with the pod). A pod made by an older image has an `adam-exec` without `active-fg`: it answers its usage line, and the pod is asked `adam-exec active` instead, which counts every command, as it always did (so a command that outlives its call started in such a pod holds it: it fails safe). A newer `adam-exec` with an older coder is harmless: nothing asks `active-fg`. Proven by the tests `a_new_mount_deletes_a_pod_with_only_background_commands`, `the_idle_sweep_spares_a_pod_with_a_background_command` and `an_adam_exec_without_active_fg_waits_as_before`.

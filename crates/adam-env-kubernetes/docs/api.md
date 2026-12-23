# API of `adam-env-kubernetes`

| Item | What |
|---|---|
| `KubeEnvironment` | the `Environment`. `connect(Settings, PodTemplate)` (in-cluster or `KUBECONFIG`), `new(Client, ..)`, `reap_idle()`, `reap_loop()`, `spawn_reaper()`, `pod_name(run)`. `set_image(run, image)` records a repository's image (ADR 0052); the next `ensure` recreates the pod when nothing runs in it. `seal(workspace)` deletes an idle pod that lacks a mount the workspace needs, and never makes one |
| `PodTemplate` | the deployment's pod, a Pod or bare PodSpec in YAML or JSON, checked at startup (it must hold one mount of the workspace volume at `workspace_root`). `render(..)` fills name, namespace, labels, annotations, swaps that mount for the run's mounts and, given an image, sets the run container's image. `sandbox_shape()` is the container's **requests** (a limit alone counts as the request), read by an exact quantity parser (`250m`, `512Mi`, `129e6`). `sandbox_limits()` is its **limits** alone, which the card declares; a limit that is not a quantity stops the start |
| `WorkspaceMounts`, `Mount`, `SlotMount`, `WorktreeDirs` | what a pod mounts of the volume. `plan(base, run_dir, slots, worktrees)` is pure. A reference slot (`Slot::writable()` false) and its mirror directory are mounted `ro`, and the annotation says `ro <path>`, so a pod made when the slot was writable is made again |

Smaller items: [settings and helpers](settings-and-helpers.md).

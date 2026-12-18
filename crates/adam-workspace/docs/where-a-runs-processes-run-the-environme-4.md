# Where a run's processes run: the environment port (4)

* `kill` is for what lives where the caller cannot reach; the caller has already killed the process it spawned, so `Local`'s
  is a no-op. `release` is idempotent, and the janitor calls it before it removes the workspace; `held_runs` lets an orphan
  sweep find what a crash left (`Local` holds nothing). `seal` is defaulted too: the caller calls it after every slot it adds (the
  file and git tools never call `ensure`), and an environment whose view of the workspace is fixed when it is made (a run pod mounts
  each slot) makes itself again then, when nothing runs in it, instead of at the next command. It never makes an environment, and
  answers `EnvError::Unavailable` while a command runs in one that lacks the slot.
* `set_image` is defaulted too, and its default **refuses**: only an environment that runs a run in a pod of its own has an
  image of the run's to choose (ADR 0052). An implementation records the choice where the run's state is, makes the pod again
  when it differs, and `repository_image_prefixes` says whether it can move a run to a repository's image at all (`None`: it
  cannot; `Some([])`: it can, and the deployment allows none). The `devcontainer` module (public) reads the file: the

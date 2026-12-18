# adam-workspace: release, seal and rebuild

- `kill` is for what lives where the caller cannot reach. The caller already killed what it spawned, so `Local`'s is a
  no-op. `release` is idempotent. The janitor calls it before it removes the workspace, and `held_runs` lets an orphan
  sweep find what a crash left (`Local` holds nothing).
- `seal` is defaulted: the caller calls it after every slot it adds. An environment whose view of the workspace is
  fixed when made (a run pod mounts each slot) makes itself again then, when nothing runs in it. It never makes an
  environment, and answers `EnvError::Unavailable` while a command runs in one that lacks the slot.
- **Breaking (ADR 0052):** `Environment::rebuild(run, use_default)` is gone. Use `set_image`, or `release` and the
  next `ensure`.

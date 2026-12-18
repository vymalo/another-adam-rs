# The coder (4)

| Variable | Meaning | Default |
|---|---|---|
| `MIRROR_IDLE_TTL` | days a mirror may go unused before the janitor removes it (never one with a worktree on it, a lock held or an unpushed `agent/*` commit); `0` is off ([mirrors](https://github.com/vymalo/another-adam-rs/blob/main/.agents/docs/reference/person-mirrors.md#the-sweep-of-idle-mirrors)) | `0` |
| `SCRATCH_IDLE_DAYS` | the idle time of a conversation: days after its last task before the janitor removes its images. A scratch project is never removed, it holds unpushed work ([thread-long scratch](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/workspace-and-environments.md#a-runs-workspace)) | `7` |
| `MAX_CHECK_CYCLES` | failed `run_checks` in a repository before the agent must stop | `3` |
| `SCRATCH_CHECK_CYCLES` | the same for a scratch project, counted apart | `5` |

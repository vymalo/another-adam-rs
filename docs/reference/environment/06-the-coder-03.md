# The coder (3)

| Variable | Meaning | Default |
|---|---|---|
| `MAX_ACCESS_TIER` | the highest access tier a person may pick for a message: `plan`, `edits`, `auto` or `bypass`. The card lists the tiers up to it, a higher one is refused, the tools check it again. `bypass` (rename and delete repositories, no consent form) is opt-in. Read by every role; a word that is not a tier is exit 78 | `auto` |
| `ALLOW_LOCAL_REPOS` | accept local paths, `file://`, plain `http://`; development and tests only | `false` |
| `WORKSPACE_ROOT` | mirrors, run workspaces, run notes. With `PERSON_MODE` `optional` or `required` the mirrors are `git/p-<label>/<host>/<owner>/<repo>.git`, one for each verified person (the label is a hash of the pseudonym, not the pseudonym), and a run with no verified person makes none and is refused; with `off` they are `git/<host>/<owner>/<repo>.git`, shared by every run. See [a mirror for each person](../../../crates/adam-workspace/README.md#a-mirror-for-each-person) | `/work` |
| `GIT_SANDBOX_SOCKET` | the Unix socket of an `adam-git-sandbox` server (an absolute path; a relative one is exit 78). Details follow the table. | unset |
| `WORKSPACE_PLACEMENT` | `shared`, `affinity` or `isolated` ([placement](../workspace-and-environments/placement.md)) | `shared` |
| `WORKSPACE_SWEEP_SECS` | how often the janitor removes finished runs' workspaces; `0` is off | `300` |

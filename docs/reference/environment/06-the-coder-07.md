# The coder (7)

| Variable | Meaning | Default |
|---|---|---|
| `GIT_AUTHOR_NAME`, `GIT_AUTHOR_EMAIL` | identity of the commits. As a GitHub App, unset: the App's bot, `<slug>[bot]` with its `<id>+<slug>[bot]@users.noreply.github.com` email, read from GitHub at startup (if GitHub cannot say, the default stays). As a GitHub App the coder also **always** publishes through GitHub's git data API, so every commit is signed by GitHub and shows Verified; a token does not | `adam-coder`, `adam-coder@users.noreply.github.com` |
| `PR_DRAFT` | open pull requests as drafts | `false` |

**`GIT_SANDBOX_SOCKET`** When it is set, the `git` commands that carry **no credential** (`status`, `add`, `diff`, `commit` and its plumbing, `worktree`, `config`, the `apply` of a patch, ...) run **there**, where no secret is readable, instead of in the coder's container; `fetch`, `push` and `ls-remote` stay in the coder, on the bare mirror, after its configuration has been put back to what the workspace writes (a key it did not write is removed). The sandbox's container must mount `WORKSPACE_ROOT` at the same path. A sandbox that cannot be reached makes those commands fail (retried as a transient failure): **they are never run in the coder's container instead**. The chart sets it, to the socket of its `git-sandbox` container, whenever `runPods.enabled` is on (the chart's section). Unset (the default, local mode, run pods off): git runs in the coder's container, which is **not** protected from the repositories a run controls ([the git sandbox](../../../crates/adam-git-sandbox/README.md))

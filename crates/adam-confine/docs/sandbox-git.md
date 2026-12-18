# The sandbox and git

## The folder's git is read-only

The sandbox never writes to, restores or deletes anything of the person's. With a mount namespace the
folder's `.git` (a linked worktree's git and common directory too) is mounted **read-only, whole**: a command
reads history (`GIT_OPTIONAL_LOCKS=0`) and edits files but cannot commit, switch branch or configure
(`git_refusal_note(output)` words the refusal for the model). A commit therefore asks the person. A
`core.hooksPath` folder and included config files inside the folder are read-only too; one missing or deeper
than the top level is named and the sandbox is `Partial`. Without a namespace it is `Partial` and says git is
unprotected.

## The app's own git

`adam-code-tools` runs `git` (`ls-files`, `rev-parse`, `status`, `apply`) through the same sandbox when the
host attached one (`EngineBuilder::local_agent_governor`, `PersonDir::with_governor`), **network off even if
the switch is on**, from an empty environment plus `GIT_CONFIG_NOSYSTEM`, `core.hooksPath=/dev/null`,
`core.fsmonitor=false`. It **fails closed**: no bare fallback. So `isolation() == Full` implies the app's git
is held. With no governor, git runs as before.

A folder inside a larger repository keeps the ignore rules above it (read-only `.gitignore`s, a synthetic empty
repository with a copy of `info/exclude`). The listing shows less, never more.

With a sandbox attached, the listing tools error when git fails instead of walking the folder (which would show ignored files such as `.env`).

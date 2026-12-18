# Overview

Given "in repo X, do Y" it

1. prepares a git worktree of X in the run's workspace (`adam-workspace`; a workspace holds several repositories, and
   a task that names none starts in a **scratch project** that is published to the repository the person names later),
2. makes the change itself, call by call (`read_file`, `write_file`, `edit_file`, `apply_patch`),
3. runs the project's own checks, at most `MAX_CHECK_CYCLES` failing cycles (`SCRATCH_CHECK_CYCLES` in a scratch project),
4. commits, pushes and opens a pull request, and
5. streams progress throughout and reports the check results, the branch and the pull request as artifacts.

**Requirements.** `git` 2.42 or later in the coder image (and in the `git-sandbox` container, which runs the same image):
the snapshot a command takes scans the refs with `git for-each-ref --exclude` (2.42), and an older git makes those calls
refuse with a message that names the version.

CPU guard (draft): [guide](../../../docs/how-to/turn-on-the-cpu-guard.md).

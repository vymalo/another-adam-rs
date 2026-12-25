# What a run changed

`Worktree::changes_since(start)` lists the files that differ between `start` and the commit the worktree is on: a `FileChange`
per file with its path, its status (added, modified, deleted, renamed) and its added and removed lines. A binary file has no
line counts. A renamed file also names the path it had.

`Worktree::start_commit` is the commit to compare with, asked before the run's first push. It is where the run's
commits left the pushed branch it continues, else where they left its base. So work of an earlier run, and commits
merged in from the base, are not counted as this run's.

[`adam-coder`](../../adam-coder/docs/files-changed.md) sends the list after a push.

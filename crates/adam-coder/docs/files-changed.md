# The files a run changed

Each `commit_and_push` that pushes also gives a `files_changed` artifact, after `branch`. It is ungated, as `branch` is. Its data is
the contract's (`steps-v1`, artifacts):

```json
{"files": [{"path": "src/a.rs", "status": "modified", "added": 3, "removed": 1}], "more": 12}
```

- The artifact always holds **the whole list** of the run, so a later push replaces the earlier list.
- It counts from the commit the run started on ([how](../../adam-workspace/docs/changes.md)).
- With several repositories pushed, a path starts with its repository's name in the workspace.
- At most 200 files are named; `more` counts the rest.
- If git cannot answer, the push still succeeds and the list is left out, with a warning in the log.

A scratch project is not pushed, so it gives no list. The helpers' work is in the same worktree, so it is counted.

Tests: `tests/tools.rs` (`each_push_lists_all_the_files_the_run_changed`).

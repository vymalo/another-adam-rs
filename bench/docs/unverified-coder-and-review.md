# The bench: unverified, the coder, the shell and the slice 3 review

Part of [tests and what is unverified](tests-and-what-is-unverified.md).

* **Unverified, even after the dry run:**
  * the coder with no `mcp.json` and the dev settings (the plan's reading of `serve.rs`);
  * the worktree's name under `/work/workspaces/<run>/<slot>`;
  * the A2A methods `GetTask` and `CancelTask` and the `usage/v1` totals as the coder answers them (read from its scripts and docs);
  * whether the coder makes model calls the script does not know (a title, say: the scripted model then answers in words);
  * ownership of files the containers write into the shared directories, and the workflow.
* **What the dry run did not prove, from the review of slice 3:**
  * that a tar made by `tar --format=posix` inside the coder image is what the parser reads;
  * that `adam-git-sandbox` makes the socket under `/work/.gitbox` in a directory the harness makes;
  * that a pusher with the work directory read-only can `git fetch` from a repository uid 10001 owns;
  * that `docker ps -a --format json` has `Image` by digest for a container made from `name@sha256:...` (the `no-task-container` check reads it);
  * that `docker kill --signal TERM` reaches OpenCode through the script's trap;
  * the wording of a failure with an external cause (`externalFailure` is a pattern, shown in the report).

# The coder agent

Adam (the `coder` profile of `adam-agent`) is a general agent (ADR 0021). Its strongest path, described here, turns a coding task into a pull request. A client sends "in repository X, do Y". The agent changes a private git worktree (a slot of the run's workspace), runs the project's checks and opens a pull request.

It is an `LlmAgent` with 20 tools of its own. It adds the screen's `questions`, `show`, `ui_catalog` and the plan's `plan_work`, `plan_check`, `plan_add` (tier `plan`). Unless `LANGUAGE_SERVERS=off`, it adds three language-server tools ([sections](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#language-servers)).
It runs on the durable runtime, over A2A. Crate: [`crates/adam-coder`](../../crates/adam-coder/README.md).

Two read-only subagents, `explorer` and `reviewer` (`crates/adam-coder/agent/subagents/`), share the worktree and budgets
of the **root run** (`ToolCtx::root_run_id`). **The tools enforce the rules**, whatever the prompt says.

- [Continuing a task](coder-agent/continuing.md)
- [Where state lives](coder-agent/state.md)
- [What the person may do on a repository](coder-agent/person-access.md)
- [Images](coder-agent/images.md), [image storage](coder-agent/image-storage.md), [the janitor](coder-agent/image-janitor.md)

Other sections (what it does, the flow as states, rules in code, secrets, limits and cancel) are in
[the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md).

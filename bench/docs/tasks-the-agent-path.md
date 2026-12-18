# The agent path

Part of the [tasks](tasks.md) guide.

A kept task runs its gold **once** at the agents' working path, the clone path (`/work/workspaces/bench/slot`). The image's whole working tree is copied there with `cp -a`, and `test.sh` runs with `/app` rewritten to that path. The result is `agentPath` in `check.json` and in the lock beside each task, with `agentPathReason`:

| `agentPath` | Reason |
|---|---|
| `pass` | |
| `fail` | `tests-fail`, or the grade's error such as `apply` |
| `not-run` | `dropped` (a dropped task makes no such run), `infra` or `timeout` |

**The agent path is an attribute, not a reason.** A `fail` never drops a task. Task tooling often assumes `/app`. Take NodeBB `05f22361`. Its gold passes 173 of 173 at `/app` and at the clone path. But the task's `/tests/parser.py` strips only a literal `/app/` prefix, so the grader finds none of the required tests ("Required tests that passed: 0"). `/tests` is the task's read-only mount.

Both arms work at the same agent path, so the attribute is the same for both and fair to report. `bench report` counts the tasks by it and rates the runs by it (section "Agent path").

The copy is a copy, not links to `/app`'s ignored entries. A linked `node_modules` makes Node resolve from `/app`, `npm install` removes the link, and the test script's writes land in `/app`. It costs one copy per kept task.

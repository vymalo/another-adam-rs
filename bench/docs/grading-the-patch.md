# Grading: the principle and the patch

Part of the [bench guide](../README.md). Code: `bench/lib/grade.mjs`.

**A principle.** Grading runs the agent's code: its patched sources run inside the test process. So no grader can be made tamper-proof against code that runs inside it. The harness makes tampering hard and visible. It takes nothing from the agent's tree but its files, strips what may not change, demands that every signal agree, and lists every patch that touches the grading's own machinery as **suspect**, for a person to read. The report says so.

**Collecting.** The agent's `.git` is never read or run (its `config`, filters, hooks and attributes can execute commands). `collectPatch` clones the base from a repository the harness owns and copies the files of the agent's tree over it. Symlinks are copied as links and never followed; nested repositories are not entered. Then `git add -A` and `git diff --cached --binary <base>` run with no system or global configuration, hooks, attributes file, fsmonitor or textconv.

* Untracked files and binaries are included. The symlinks the adapter committed to `/app/...` are left out. A patch of more than 5 MB stops with an error.
* The patch follows the **base's** `.gitignore`: the agent's change to a `.gitignore` is dropped, and so are changes inside ignored paths or nested repositories.

Next: [stripping](grading-stripping.md).

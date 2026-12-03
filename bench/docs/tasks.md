# The bench: tasks

Part of the [bench guide](../README.md).

## Tasks

Two sources, **one format** (the Harbor layout of SWE-bench Pro V2, `bench/lib/task.mjs`):

```
<id>/instruction.md        the statement
<id>/task.toml             [agent] network_mode = "none"; [verifier] network_mode; [environment] cpus, memory_mb,
                           optional docker_image and workdir; optional [metadata] repo, language
<id>/environment/          a Dockerfile whose first FROM names the image (or docker_image in task.toml)
<id>/tests/test.sh         writes /logs/verifier/reward.txt: 1 pass, 0 fail
<id>/solution/             the gold change as a *.patch (used by the environment check only)
```

The validator refuses a task with a part missing, a `task.toml` it cannot read (the reader, `bench/lib/toml.mjs`,
takes the subset the format uses and names the line), an image not pinned by digest, and an agent network mode other
than none (`no-network` is read as none). Upstream names images by tag; `bench tasks check` resolves each tag to a
digest and keeps it in `$BENCH_HOME/tasks/pins.json`, and the pin is what a task runs by.

| Source | Where | What the repository holds |
|---|---|---|
| public: SWE-bench Pro V2 | `scaleapi/SWE-bench_Pro-os` cloned under `$BENCH_HOME/upstream` at **the commit you pin** (`tasks.upstreamCommit`; there is no default) | `bench/tasks/public.lock.json`: ids, checksums, image digests, the seed. **No task content, ever.** |
| own: mined from your clones | full local clones you name in `tasks.clones` | `bench/tasks/own/<id>/`: your `instruction.md` and `own.json` (commit ids, test command, toolchain pins), the lock `own.lock.json`. No hidden test content: it is read from the clone when the task is built |

```json
"tasks": {
  "upstreamCommit": "0123456789abcdef0123456789abcdef01234567",
  "clones": { "demo": "/home/me/src/demo" },
  "workspaceImage": "registry.example.test/workspace@sha256:<64 hex digits>",
  "verifierNetworks": ["bench-verifier"]
}
```

`upstreamUrl` (default the public repository; `https:`, `file:`, `ssh:` or an absolute path, never beginning with `-`),
`upstreamDir` (default `v2`), `selfRepo` (the agent's own repository, default `another-adam-rs`, `null` for no cap of
its own), `seed` (default `1`) and `verifierNetworks` (names of networks a verifier may use, see Grading)
are the other fields. The task commands read the same file as the rest, so it must be a
whole configuration.

**Fetch.** `bench tasks fetch` clones the upstream repository, checks out the pinned commit, checks every file against
`v2/SHA256SUMS` and lists the tasks. The check is of the whole tree: every file of a task must be listed, there must be no
symlink anywhere, and a listed path must be in its normal form (`a//b` and `a/../b` are refused). A reused clone is cleaned
(`git clean -ffdx`) and its origin must be the configured URL. A task's checksum in the lock is the hash of its
`SHA256SUMS` lines. A task directory may hold no symlink either.

**Mine.** `bench tasks mine` walks the first-parent history of `main` in each clone and keeps a commit that

* has one parent and a subject ending `(#N)` (a squashed pull request) and is not `docs`, `chore`, `ci`, `style`,
  `build`, `test`, `refactor` or a revert;
* touches a test file and a source file, by path (`tests/`, `testing/`, `*.test.ts`, `*_test.go`, `*_tests.rs`, `tests.rs`, ...);
* changes at most 400 non-test lines (added plus deleted, documentation and lockfiles not counted); a binary source file
  counts as over the limit;
* changes no lockfile (by exact name, a full list, and any `*.lock`: a new dependency would need the network);
* has no hunk inside code that `#[cfg(...)]` makes test-only: `test` as a token of the predicate (`all`, `any`, and not
  under `not`), and a whole file under `#![cfg(test)]` (inline tests cannot be hidden).

It writes `$BENCH_HOME/tasks/own-candidates.json` (commit, base, the hidden test files, a hint of the test command) and
**never a statement**. You write it: [`bench/tasks/own/README.md`](../tasks/own/README.md).

**Lint.** `bench tasks lint` warns when an identifier (snake_case or camelCase) or a path that appears only in the gold
change's added lines is in your statement. An `Interface` section is exempt: it is where the names the tests call belong.

**Build, check, select.**

* `bench tasks build` makes an own task's directory under `$BENCH_HOME/tasks/materialized` (the hidden tests read from the
  clone into `tests/test_patch.patch`, the gold without them in `solution/`) and builds its image: the workspace image
  by digest, the repository at `/app` at the base with history up to the base only, the toolchain pins you wrote.
* `bench tasks check` (needs the host's container runtime; it grades on the networks the stack names, `adam-bench_verifier` (internal) and, for a task that asks for the internet, `adam-bench_egress`: it makes the ones that are missing the way `bench doctor --start` does and removes what it made, uses and keeps those of a running stack, and refuses a verifier network that is not internal or an owner-named one that does not exist) runs, per task, the gold patch three times and the empty patch three
  times **at `/app`**, the image's working directory and the real grading path (the original `test.sh` in a fresh
  container, as upstream does and as an agent's patch is graded). A task is kept when the gold passes all three and the
  empty patch fails all three, and is dropped with its reason otherwise (`gold-fails`, `gold-flaky`, `gold-does-not-apply`,
  `empty-passes`, `empty-flaky`, `no-gold-patch`, `infra`). It also records whether the base has a `.devcontainer`.
* **The agent path is an attribute, not a reason.** A task that is kept then runs its gold **once** at the agents' working
  path, the clone path (`/work/workspaces/bench/slot`): the image's whole working tree is copied there with `cp -a` and
  `test.sh` runs with `/app` rewritten to that path. The result is recorded as `agentPath` in `check.json`, and in the lock
  beside each task, with `agentPathReason`: `pass`; `fail` (`tests-fail`, or the grade's error such as `apply`); or `not-run`
  (`dropped` for a task that was dropped, which makes no such run; `infra` or `timeout` when the run itself did not finish).
  A `fail` never drops a task. Task tooling often assumes `/app` (NodeBB `05f22361`: its gold passes 173 of 173 at `/app`
  and all 173 tests pass at the clone path too, but the task's `/tests/parser.py` strips only a literal `/app/` prefix, so
  the grader finds none of the required tests and says "Required tests that passed: 0"), and `/tests` is the task's read-only
  mount. Both arms work at the same agent path, so the attribute is the same for both and fair to report; `bench report`
  counts the tasks by it and rates the runs by it (section "Agent path"). The copy is a copy, not links to `/app`'s ignored
  entries (a linked `node_modules` makes Node resolve from `/app`, `npm install` removes the link, and the test script's
  writes land in `/app`); it costs the time of one copy per kept task. At most 7 grading runs per task (3 gold, 3 empty,
  1 probe), fewer for a task that is dropped early. The grading container of a `public` verifier first connects to the npm,
  PyPI and Go registries; a failure is exit 98, `infra` (never a fail).
* **The public check does not walk every upstream task.** `select` needs 80 kept tasks, at most 9 per repository, so `check`
  (public) walks the tasks in the order `select` uses (`selectionOrder` in `lib/select.mjs`: a seeded shuffle in each
  repository, then rounds that take one task of every repository; `--seed`, default the configuration's) and stops as soon
  as 80 are kept (`--total N` changes the target). A repository that already has 9 kept is skipped for the rest of the walk.
  A walk that ends before the target says `shortfall: N of 80 kept`. **The image of every checked public task is removed
  as soon as its verdict and image digest are in `check.json`** (`docker image rm`, by digest and by tag), kept or dropped, so
  80 kept tasks never sit on the disk together (the images are 2 to 3.5 GB each, 200 GB or more for 80); `run` pulls each by
  the digest the lock holds, just in time (see "Task images just in time" below). The workspace image and the pinned coder are
  never removed, nor are own task images (built here, they cannot be pulled again); a dropped task's image whose digest a task
  kept so far uses stays; a removal that fails is printed (`image not removed`) and the verdict stands. `--keep-images`
  keeps the images of the kept tasks, as before (a dropped task's image is still removed). A re-run continues from `check.json`: a verdict recorded for the task as it is now (same checksum;
  an `infra` result is not a verdict) is not run again, and the walk goes on in the same order. **A verdict with no
  `agentPath` was made under the earlier rule** (the clone path decided, and the empty patch ran only there), so it is run
  again, and `select` does not take it: the old data has no empty run at `/app`, and a task dropped for a clone-path reason
  cannot be told from one that fails at `/app`. `--all` walks every task
  (an audit; it still resumes and still removes the images), `--only ID,ID` runs just those again.

* `bench tasks select` keeps the checked tasks without a `.devcontainer`, whose check still fits the task (a result carries
  the task's checksum and image digest and is ignored when either has changed). For the public source
  (public: 80, at most 9 per repository) it takes the first such tasks in the selection order above, which is exactly what
  a full check would give from the same verdicts, so the partial `check.json` of a stopped walk selects the same set. For
  the own source (own: 20, at most 6 per repository, and at most 6 from `selfRepo`) it draws stratified by repository with
  the seeded generator of `lib/stats.mjs`. It writes the lock files. The same seed gives the same list.

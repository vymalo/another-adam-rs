# The bench: the dry run

Part of [doctor and the dry run](doctor-and-the-dry-run.md).

`cargo xtask bench dry-run` (Docker-gated: `BENCH_TEST_DOCKER=1`; a failure under `BENCH_TEST_REQUIRE_DOCKER=1`) runs both agents through three tasks of `bench/tasks/self/` on the stack. A scripted model (`lib/agent-script.mjs`, `lib/scripted-model.mjs`) tells callers apart by their tools and the task by a `[mock:<name>]` marker.

The harness runs in a process group of its own. When the job ends or is killed, a second process stops the whole group, so a stopped dry run leaves no `resume-child`. One that outlived it once rebuilt the self images under the next run, which failed with `No such image` (`tools/xtask/tests/killed_jobs.rs`).

| Task | Statement | The scripted model writes | Grade |
|---|---|---|---|
| `hello` | create `hello.txt` holding `hello` | `hello.txt` with `hello` | 1 |
| `fix-add` | fix `add` in `add.mjs` (a hidden `node --test`) | `add.mjs` with `a + b` | 1 |
| `wrong` | create `bye.txt` holding `farewell` | `bye.txt` with `goodbye` | 0 |

The images are built from the pinned coder image (`ARG BASE_IMAGE`), which has Node, git and `sh`. The dry run sets `limits.minutes` to 10, the key a real run reads. The phases: [the three phases](dry-run-phases.md).

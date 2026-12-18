# Own tasks

Tasks mined from your own public repositories and written up by you. This directory holds only what is public: for each task `<id>/instruction.md` (the statement) and `own.json` (commit ids and the test command). The hidden tests are **not** here: `bench tasks build` reads them from your clone.

## How to write one

1. `bench tasks mine` lists candidates in `$BENCH_HOME/tasks/own-candidates.json`. It writes no statement.
2. Pick one. The id is `<repo>-<pull request number>`, for example `adam-rs-142`. Make that directory.
3. Write [`own.json`](own-json.md): the candidate's fields and the test command you checked by hand.
4. Write `instruction.md` **from the intent of the pull request, never from its body or its diff**: the body often describes the solution. Say what is wrong or missing, as an issue would, and what behaviour is expected.
5. If the hidden tests call names that do not exist at the base, add a `## Interface` section listing them with signatures. Without it the task is unfair. Nothing else in the statement may name what only the solution adds.
6. `bench tasks lint demo-12` warns on any identifier or path only the gold change adds that the statement names outside `Interface`. Fix it, or accept one on purpose.
7. `bench tasks build demo-12`, then `bench tasks check --source own --only demo-12`. A task whose tests pass before the change, fail after it, or flap is dropped with its reason.

The statement and the commit ids are public: write nothing private in them.

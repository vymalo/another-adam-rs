# The bench: substitutions, running the checks

Part of [the substitutions](the-shared-prompt-substitutions.md). Adam has `run_checks` and a cycle limit. OpenCode runs the checks with `shell`.

| Where | adam's words | OpenCode's words |
|---|---|---|
| how-5-run-checks | Run the discovered checks with `run_checks` (only those) | Run the repository's discovered checks with `shell` (only those) |
| how-5-pr-allowed | a pull request is only allowed for exactly the code the checks passed on. | a change is only as good as the code the checks passed on. |
| how-6-scratch-cycles | , and {{scratch_check_cycles}} times in a scratch project (counted apart; a cycle is one failed `run_checks`) | (a cycle is one failed run of the checks) |
| how-6-no-tools-again | do not call `run_checks`, `commit_and_push` or `open_pull_request` again. | do not run the checks again. |
| how-6-pre-existing | A failure the tool calls PRE-EXISTING (the command fails on the base branch too) is not yours and costs no cycle: add no error to it and go on. The pull request is allowed and says so. | A failure that is the same on the base branch (PRE-EXISTING) is not yours and costs no cycle: add no error to it and go on, and say so in your final answer. |

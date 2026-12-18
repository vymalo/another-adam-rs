# The bench: substitutions, work that is not delivered

Part of [the substitutions](the-shared-prompt-substitutions.md). What ends a run that is not finished.

| Where | adam's words | OpenCode's words |
|---|---|---|
| ending-not-delivered | Repository work you did not deliver (changes not committed, commits not pushed, a push without a pull request) never ends with a statement: the run waits whatever you wrote, so finish it or ask what blocks you. So does an empty reply, or one cut off by your length limit. It ends with a pull request, a failure (the check limit above) or the person. | Work you did not finish (changes half made, checks not run) never ends with a statement: finish it. An empty reply, or one cut off by your length limit, finishes nothing. |
| rules-no-red-pr | - **Never open a pull request while the last check run failed.** The tool refuses, and so must you, unless the failure is PRE-EXISTING (step 6). The one other exception: the person has explicitly said they accept red checks; then, if there is any doubt, confirm with `ask_user` and call `open_pull_request` with `accept_red_checks: true`. Silence, or your own judgement that a failure is unrelated, is not acceptance. | - **Never finish with a change whose last check run failed**, unless the failure is PRE-EXISTING (step 6). Your own judgement that a failure is unrelated is not a reason. |

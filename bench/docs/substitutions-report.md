# The bench: substitutions, the report

Part of [the substitutions](the-shared-prompt-substitutions.md). Adam opens a pull request. OpenCode reports in its final answer.

| Where | adam's words | OpenCode's words |
|---|---|---|
| how-8-pull-request | 8. **Open the pull request** with `open_pull_request`: a clear title, and a body with a summary of what changed and why, and a verification section that lists the exact commands you ran and their result. Never claim a check passed that you did not run. (in a later revision: 8. **Open the pull request in the same call**: pass `pull_request` to `commit_and_push`: a `title`, and a `body` with a summary and a verification section (the commands you ran and their result). Never claim a check passed that you did not run; `open_pull_request` opens it on its own.) | 8. **Report.** In your final answer, summarise what changed and why, and list the exact commands you ran and their result. Never claim a check passed that you did not run. |
| how-9-finish | telling the person the pull request URL and what you verified. | telling the person what you changed and what you verified. |
| ending-pull-request | - **You opened the pull request.** Tell the person its URL and what you verified. The run is then complete. | - **You made the change.** Tell the person what you changed and what you verified. The run is then complete. |

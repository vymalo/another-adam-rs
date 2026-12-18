# The bench: the shared prompt's substitutions

Part of the [bench guide](../README.md). The four shared sections name tools OpenCode has no counterpart for (`prepare_workspace`, `run_checks`, `ask_user`, `commit_and_push`, `open_pull_request`, `share_file`, `start_scratch`, `request_repository`). The sentence that uses one is rewritten to a fixed neutral sentence, or dropped. Here the repository is already checked out, nobody answers a question, and the harness collects the working tree, so there is no pull request.

![The shared prompt. Adam's file at the pin gives four sections, kept word for word. The substitution table maps them into shared-prompt.md, which OpenCode reads as instructions.](img/shared-prompt.svg)

Every replaced or dropped phrase, by topic:

* [Understanding the task](substitutions-understand.md)
* [The workspace and the file tools](substitutions-workspace.md)
* [Running the checks](substitutions-checks.md)
* [Commit and screenshot](substitutions-commit.md)
* [The report](substitutions-report.md)
* [A missing toolchain](substitutions-toolchain.md)
* [How a turn ends](substitutions-ending.md) and [work that is not delivered](substitutions-undelivered.md)
* [The rules you must not break](substitutions-rules.md)

Renames outside those spans: none at `3f668c3` (`edit_file` 1 time at `2d5d0b3`).

How the text reaches OpenCode, and what is unverified: [delivery](the-shared-prompt-delivery.md).

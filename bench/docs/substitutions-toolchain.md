# The bench: substitutions, a missing toolchain

Part of [the substitutions](the-shared-prompt-substitutions.md). Adam asks. OpenCode says so in its final answer.

| Where | adam's words | OpenCode's words |
|---|---|---|
| toolchain-which-tools | When `run_checks`, `run` or `run_command` says the workspace has no `mvn` | When a command says the workspace has no `mvn` |
| toolchain-result-says | The result says which environment lacks the tool and how the tool gets there. | (nothing) |
| toolchain-ask | Tell the person which toolchain is missing and what you needed it for, with `ask_user`, and wait for their answer. | Say which toolchain is missing and what you needed it for in your final answer. Nobody can answer questions in this run. |
| toolchain-install | with `run` only (`run_checks` is for the project's real checks: an install that passes is not a check of the code, and running it would only spend a cycle or pass the gate on nothing) | with `shell` (an install that passes is not a check of the code) |

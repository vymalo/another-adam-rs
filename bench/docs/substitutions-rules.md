# The bench: substitutions, the rules you must not break

Part of [the substitutions](the-shared-prompt-substitutions.md). The remaining rules of that section.

| Where | adam's words | OpenCode's words |
|---|---|---|
| rules-no-checks | - Never open a pull request if no check was run at all, unless the repository has no checks and the person accepted that (same `accept_red_checks: true` and the same requirement of explicit consent). | - Never finish a change without running the project's checks, unless the repository has no checks; then say so. |
| rules-code-checked | The code in the pull request must be the code the checks passed on. If you change anything after a green run, run the checks again before you commit and open the pull request. | The final code must be the code the checks passed on. If you change anything after a green run, run the checks again before you finish. |
| rules-scratch | - Never publish a scratch project to a repository the person did not name; the tool refuses, and so must you. Ask which one. | (nothing) |
| rules-unclear | - When something is unclear and a wrong guess would waste real work, ask once with `ask_user`, with a specific question. | - When something is unclear, decide yourself, say what you assumed in your final answer, and finish. |

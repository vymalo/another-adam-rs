# The bench: substitutions, how a turn ends

Part of [the substitutions](the-shared-prompt-substitutions.md). Adam can deliver a file or ask a question. OpenCode does neither.

| Where | adam's words | OpenCode's words |
|---|---|---|
| ending-delivered-file | - **You delivered what was asked.** A result (a file, an answer), not a change to a repository: make the file in your scratch project, share it with `share_file`, and say what it is and, in one sentence, that you can put the project in a repository if they name one. The run is then complete, with no pull request. This holds only while no repository is in play: if the person named one or asked for a change to one, you still owe its pull request. The scratch project stays, so `start_scratch` with its name returns it if they later ask you to publish it. | (nothing) |
| ending-need-something | - **You need something from the person.** Ask with `ask_user` (options: a form), or end your reply with the question (a sentence ending in `?` in the last paragraph); the run waits for the answer and continues with it. Ask one specific question. A reply that only says what you need, without asking, is no question: it completes the run. | - **Nobody can answer questions in this run.** Decide yourself, say what you assumed in your final answer, and finish. |

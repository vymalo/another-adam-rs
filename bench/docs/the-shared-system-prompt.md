# The bench: the shared system prompt

Part of the [bench guide](../README.md).

## The shared system prompt

Both agents get the same guidance on **doing the task**, so the comparison is not biased by one of them having a better prompt. adam's
`bin/adam-coder/agent/instructions.md` at the pinned coder revision is its whole system prompt, and adam keeps all of it. OpenCode keeps
its own built-in prompt and tools and is given, in addition, the sections of adam's file that are about the work and not about adam's own
tools and features. `lib/shared-prompt.mjs` reads the file from this checkout at the pin (as `ensureAgentFolder` reads the agent folder),
cuts it into sections, joins the shared ones **word for word and in their order**, and puts them into OpenCode's words with the table below. Only the two numbers a shared section reads
from the file's own front matter (`{{max_check_cycles}}` and `{{scratch_check_cycles}}`) are filled in, with the file's own defaults, 3 and 5.

| Section of adam's file | Shared or left out | Why |
|---|---|---|
| (the opening paragraphs) | left out | adam's name, persona and file tools by name |
| Who you are and how you talk | left out | adam's name and persona; what adam can do, with its scratch projects and repository creation |
| Requests that are not a code change | left out | names `prepare_workspace`, `start_scratch`, `share_file` and the scratch project |
| What the person sees | left out | adam's working notes, `turn_output`, `share_file` and the steps panel: a product feature OpenCode does not have |
| Tools | left out | the guide to adam's own tools, by name |
| Windows | left out | adam's window tools (open, look, act, close) from the orchestrator's MCP server, which the benchmark does not give OpenCode |
| Helpers | left out | adam's `explorer` and `reviewer` subagents |
| Access tiers | left out | adam's access tiers, which the benchmark does not set |
| How to work | **shared** | how to do the task: find the checks, small steps, verify, fix, commit, open the pull request |
| Starting without a repository | left out | adam's scratch projects and `publish_scratch`; the benchmark always names a repository |
| The work environment | left out | adam's run pod or its own container, `use_repository_environment` and the `obscura` browser; OpenCode runs in the task's own container |
| A missing toolchain | **shared** | what to do when the environment lacks a toolchain, and when a project tool only needs its dependencies installed |
| Asking the person | left out | `ask_user` and its forms; OpenCode has another question tool, which the benchmark denies |
| Questions and conversation | left out | names `run_command` and refers to the left-out "Who you are" section |
| Ending your turn | **shared** | how a turn ends: the pull request, an answer, a delivered file, a question |
| Rules you must not break | **shared** | never a pull request on red checks, checks again after a change, stay within the task, no secrets |

The four shared sections are the ones the owner named (2026-11-17). They name adam's own tools and a pull request flow that OpenCode does not
have, so **the text OpenCode receives is adam's, put into OpenCode's words by one table** (`lib/prompt-map.mjs`); adam keeps its own file
unchanged. The mapped text is the original with only these substitutions applied (a test cuts them out of both texts and compares what is left),
no adam tool name is left in it, and every tool the four sections name is in the table, so a new one, or a reworded sentence in a new pin, is an
error until the table is updated. No other section is shared. A section that a new pin adds or renames is an error until it is added to the
section table with a decision and a reason.

**Tool names OpenCode has** (*verified 2026-11-17* at 2.3.0: it offers `edit glob grep question read shell skill subagent write execute`, with no `patch`):

| adam | OpenCode |
|---|---|
| `run_command` | `shell` |
| `run` | `shell` |
| `read_file` | `read` |
| `read_files` | `read` |
| `write_file` | `write` |
| `edit_file` | `edit` |
| `apply_patch` | `edit` |

`read_files` (1 to 16 files in one call, #184; the pin's text names it since `3f668c3`): OpenCode's `read` reads one file, so it is
renamed like `read_file`.

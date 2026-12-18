# The bench: the shared system prompt

Part of the [bench guide](../README.md).

Both agents get the same guidance on **doing the task**. So a prompt cannot bias the comparison. adam keeps its whole `instructions.md`, at the pinned coder revision. OpenCode keeps its built-in prompt and tools and also gets the sections of adam's file that are about the work. `lib/shared-prompt.mjs` joins the shared sections **word for word and in their order** and puts them into OpenCode's words with one table. It fills in only `{{max_check_cycles}}` and `{{scratch_check_cycles}}`: 3 and 5.

**Shared (the four the owner named, 2026-11-17):** "How to work", "A missing toolchain", "Ending your turn", "Rules you must not break".

**Left out:** every other section: persona, adam's own tools, product features OpenCode lacks. The list: [left out](the-shared-prompt-left-out.md).

The table is `lib/prompt-map.mjs`; adam's file is unchanged. A test cuts the substitutions out of both texts and compares the rest. A new tool name, a reworded sentence or a new section in a pin is an error until the table is updated.

**Tool names OpenCode has** (*verified 2026-11-17* at 2.3.0: `edit glob grep question read shell skill subagent write execute`, no `patch`):

| adam | OpenCode |
|---|---|
| `run_command`, `run` | `shell` |
| `read_file`, `read_files` | `read` |
| `write_file` | `write` |
| `edit_file`, `apply_patch` | `edit` |

`read_files` (1 to 16 files; in the pin's text since `3f668c3`) is renamed like `read_file`. The phrases that differ: [the substitutions](the-shared-prompt-substitutions.md).

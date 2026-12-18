# The bench: agent variants

Part of the [bench guide](../README.md). The owner decided this on 2026-11-20. The configuration's `agents` lists the cells to run (default `adam` and `opencode`, the two of ADR 0048); each runs in every arm. One agent is allowed, to compare models or arms. `lib/variants.mjs`:

| Variant | Driver | What it is given |
|---|---|---|
| `adam` | adam | adam-coder as it ships: its whole `instructions.md` and every tool (42 at the pin) |
| `adam-lean` | adam | the same binary; 13 tools (`LEAN_TOOLS`), a prompt of the opening paragraphs and the four work sections (`LEAN_SECTIONS`), no subagents or skills; variables only the dropped sections read are removed (adam refuses an unused one, exit 78) |
| `opencode` | OpenCode | its prompt plus the `owner` profile: the four [shared sections](the-shared-system-prompt.md) |
| `opencode-prompt` | OpenCode | its prompt plus the `work` profile: the four sections and "Helpers" (adam's `explorer` and `reviewer` become `subagent`) |
| `opencode-bare` | OpenCode | its built-in prompt only |

Prompts are read from adam's file **at the pinned coder revision**. A later change to `instructions.md` changes no cell. adam-lean's folder is rebuilt when `LEAN_RECIPE` changes.

What one call sends, in the dry run (`BENCH_DRYRUN_REQUESTS_DIR`, pin `e46c8f4`). `adam`: 94 KB (prompt 31, 42 tools 62), `adam-lean` 31 KB (11 + 20), `opencode` 25, `opencode-prompt` 26, `opencode-bare` 20.

More: [reasoning arms and per-call records](agent-variants-measurement.md), [tree collection and the quality review](agent-variants-review.md).

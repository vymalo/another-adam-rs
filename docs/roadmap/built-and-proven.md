# Roadmap: built and proven

Part of the [roadmap](../../ROADMAP.md). Proven means CI runs it.

| What | Proof |
|---|---|
| The durable loop: journaled steps, leases, a run resumed by any worker, state as a head and an append-only transcript (ADR 0055) | the store suite on PostgreSQL 18, MongoDB 5.0 and 8.0, and SQLite |
| The A2A 1.0 server and its extensions | the dev stack's end-to-end scripts, on a scripted model |
| Folder agents, `#[tool]`, subagents, MCP servers | CI, on mocks |
| A folder says how its history is summarised ([`compaction`](../reference/agent-files/compaction.md), ADR 0039) | `a_long_run_is_summarised_with_the_folders_prompt` in `crates/adam-assembly/tests/compaction.rs`, on a scripted model |
| The coder's tools: paged reads, plan, skills, background commands, language servers (ADR 0044) | CI, on mocks |
| `APPROVAL_TOOLS` names the tools whose calls wait for the person's yes; a call nobody answers is refused after 24 hours ([`approvals/v1`](../reference/extensions/approvals.md)) | `bin/adam-agent/tests/agent.rs` and `the_ask_says_when_it_expires_and_the_task_goes_on_after_it` in `crates/adam-a2a-runtime/tests/approvals.rs`, on mocks |
| A subagent in the background, as a session (ADR 0045): the coder keeps its `reviewer` open across rounds, then closes it; the `explorer` is `sealed` too, and a kept-open helper is still there at the person's next message (slice 8) | `the_coder_keeps_its_reviewer_open_across_rounds_and_closes_it`, `the_coder_keeps_its_explorer_open_across_rounds_and_closes_it` and `a_helper_kept_open_is_still_there_at_the_persons_next_message` in `crates/adam-coder/tests/agent_files.rs`, on a scripted model |
| An answer names its [sources](../../crates/adam-llm-agent/docs/sources.md), and a coder run the [files it changed](../../crates/adam-coder/docs/files-changed.md) (`steps/v1`) | `crates/adam-a2a-runtime/tests/sources.rs` and `each_push_lists_all_the_files_the_run_changed` in `crates/adam-coder/tests/tools.rs`, on a scripted model |
| [Code in a question's option](../reference/extensions/questions.md), for a client that says it reads it | `crates/adam-ui/tests/questions.rs` (`an_options_code_…`) and the vectors of `adam-questions`; no client sends the word yet |
| A plain subagent [asks the person](../reference/child-runs/wait.md#who-may-ask-the-person) through the run that waits for it | `a_waited_helper_asks_the_person_on_the_parents_task` in `crates/adam-a2a-runtime/tests/child_sessions.rs` and `the_set_of_a_waited_helper_is_answered_on_the_run` in `crates/adam-engine/tests/questions.rs`, on a scripted model |
| Run pods, the egress proxy and the git sandbox | the `run-pods` CI job on kind |
| Crates by concern ([building blocks](../architecture/05-building-block-view.md)) | CI and the store suite |
| The release flow: a tag publishes the coder and agent images, a chart and `adam-agent` archives with `SHA256SUMS` | the `v0.25.0` run (every job passed); anonymous manifest requests for the three packages answered `200` (2026-12-08). Signatures not verified |
| Hooks (ADR 0050): hooks, `plugins:`, `audit`, the program adapter, the hooks file and switch, `config.hooks.*`; the coder registers `audit` and the dev program vetoes every push | `cargo xtask dev e2e hooks` in the coder workflow (job `build and smoke-test the image`, step `Compose e2e`), green on main in run 50249390708 (2026-12-18) |

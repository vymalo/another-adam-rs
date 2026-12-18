# Where it sits (4)

| Source case | What it pins down |
|---|---|
| `an_empty_source_yields_nothing` | no run, no skip, `next: None`; a label, if any, is not blank |
| `pages_are_disjoint_and_cover_every_run_once` | seven runs three a page: each once, nothing else; no page lists more than the limit |
| `the_cursor_resumes_after_the_last_item` | the page after a cursor holds nothing before it; the same cursor answers the same page; the rest follows |
| `skipped_runs_are_counted_not_yielded` | two states that are not conversations and an unreadable one are counted, the two conversations yielded |
| `a_page_holds_only_the_query_s_agent_statuses_and_times` | the query's agent and statuses only; `since` inclusive, `until` exclusive |
| `a_run_keeps_its_bookkeeping_and_conversation` | id, agent, conversation id, status and conversation as seeded; no recorded request, no artifact |
| `a_run_keeps_its_json_artifacts_in_order` | the seed's three JSON artifacts (`checks`, a plain value with no media type, `pull_request`), data and order kept: what the outcome contract is read from |

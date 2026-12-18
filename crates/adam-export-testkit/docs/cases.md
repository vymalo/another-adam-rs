# adam-export-testkit: the cases

## Source

| Case | Pins down |
|---|---|
| `an_empty_source_yields_nothing` | no run, no skip, `next: None` |
| `pages_are_disjoint_and_cover_every_run_once` | seven runs, three a page; none repeated or over the limit |
| `the_cursor_resumes_after_the_last_item` | the same cursor gives the same page |
| `skipped_runs_are_counted_not_yielded` | non-conversations and unreadable runs are counted |
| `a_page_holds_only_the_query_s_agent_statuses_and_times` | `since` inclusive, `until` exclusive |
| `a_run_keeps_its_bookkeeping_and_conversation` | id, agent, status and conversation as seeded |
| `a_run_keeps_its_json_artifacts_in_order` | three artifacts, data and order kept |

## Sink

| Case | Pins down |
|---|---|
| `an_empty_sink_finishes_with_nothing` | `finish` on nothing leaves it empty |
| `records_arrive_in_order_once_finished` | five records, in order, after `finish` |
| `finish_twice_is_harmless` | the second `finish` adds nothing |
| `a_put_after_finish_is_refused` | `Internal`, nothing written |
| `a_record_reads_back_whole` | every optional field reads back equal |

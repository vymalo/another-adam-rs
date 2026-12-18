# The stronger tests (feature `stronger`) (5)

| Port | Case | Invariant |
|---|---|---|
| `Memory` | `the_audience_limit_holds_under_writers` | exactly the bound's worth of writers win, the rest are `AudienceFull`, the audience serves the winners' lessons |
| `Memory` | `the_last_slot_goes_to_one_writer_when_a_new_lesson_and_a_revival_race` | a revival and a new lesson share one free slot |
| `Memory` | `a_retried_record_lands_once_under_writers` | one key is one lesson with one creation time |
| `Memory` | `a_record_and_a_retire_leave_one_lesson_in_one_state` | the lesson survives whole and is retired by the next retire |
| `Memory` | `concurrent_retirements_answer_one_record` | a retirement is stamped once |
| `Memory`, `SiMemory`, `Evidence` | `two_scopes_racing_never_cross` | each configured scope holds its own bound |
| `SiMemory` | `the_scope_limit_holds_under_writers`, `the_attempt_limit_holds_under_writers` | problems per scope and attempts per problem |
| `SiMemory` | `a_retried_record_lands_once_under_writers`, `the_first_observation_is_the_record_under_writers` | an attempt id is one attempt, observed once |
| `Evidence` | `the_scope_limit_holds_under_writers`, `a_resubmission_replaces_whole_under_writers` | records per scope; a record is one writer's evidence, never a mix |

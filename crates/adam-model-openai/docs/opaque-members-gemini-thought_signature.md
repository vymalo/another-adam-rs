# Opaque members (Gemini `thought_signature`)

A provider's members this client does not model (`extra_content` on a message or on a tool call, such as
Gemini 3's `extra_content.google.thought_signature`) are kept value for value, streamed or not, stored
with the turn, and sent back only to the model alias and endpoint that made them (a run that switched
model sends none). In a stream, a call's members merge across its deltas by index: objects merge
member-wise, a scalar's last value wins, strings are never concatenated. adam's own `extra_content.adam`
is stripped. Tests: `tests/http.rs` (`a_tool_calls_extra_content_survives_the_next_request`,
`streamed_tool_call_extra_content_survives_the_next_request`,
`a_streamed_extra_content_split_across_deltas_is_merged_and_survives_a_journal_round_trip`,
`opaque_members_are_dropped_when_the_run_changes_model`). Google's docs do not show a streamed chunk:
the streamed shape is *unverified* (2026-12-03).

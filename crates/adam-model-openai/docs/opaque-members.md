# adam-model-openai: a provider's opaque members

Members this client does not model are kept value for value, streamed or not. An example is `extra_content` on a message or tool call (Gemini 3's `thought_signature`). They are stored with the turn. They go back only to the alias and endpoint that made them. A run that switched model sends none.

In a stream a call's members merge across its deltas by index. Objects merge member-wise. A scalar's last value wins. Strings are never concatenated. adam's own `extra_content.adam` is stripped.

Tests: `tests/http.rs` (survival across requests, streamed merge and journal round trip, dropped on a model change).

Google's docs do not show a streamed chunk, so the streamed shape is *unverified* (2026-12-03).

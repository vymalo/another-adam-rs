# Usage members of a call report

Every member below is additive: the extension URI stays `usage/v1`, and a reader that names the members it knows ignores them. None appears in the task's `totals`.

| Member | Meaning |
|---|---|
| `urgency` (ADR 0098) | Present when the call asked for more than an interactive stream: `asked`, the `mechanism` that served it, and `note` (`served`, `cause`) only when adam ran it more immediately (dearer) than asked. Words come from `Urgency::as_str`, `Mechanism::as_str`, `Downgrade::as_str`, so a new variant reaches the wire unchanged. An interactive call has none |
| `billingId` | The gateway's `billing_id` for the call: opaque, at most 128 bytes. Left out (never `null`) when the call was not debited |
| `responseId` | The provider's id for the response (`resp_...`), opaque, at most 128 bytes. A client names it to the gateway to read the call's context breakdown (`GET /openai/v1/responses/{id}/context`). Only for the Responses wire; chat completions, Anthropic calls and compaction summaries have none. Left out, never `null`, never invented. Held by `UsageEvent::response_id` (`with_response_id`) |

Tests in `src/usage.rs`: `an_interactive_call_has_no_urgency_member_*`, `a_downgraded_call_says_the_note_*`, `the_event_round_trips_*`, `a_call_report_carries_the_billing_id_only_when_there_is_one`, `a_call_report_carries_the_response_id_only_when_there_is_one`.

# adam-a2a-runtime

`RuntimeTaskBackend`: the `adam_a2a::TaskBackend` implemented over
`adam_runtime::Runtime`, so any adam-rs agent can be served as an A2A agent.

## Where it sits

The glue between two ports: it implements the backend seam of
[`adam-a2a`](../adam-a2a/README.md) using [`adam-runtime`](../adam-runtime/README.md)
(and through it whatever `Store` the runtime holds). It is reusable by any
agent; [`adam-coder`](../../crates/adam-coder/README.md) uses it.

## File parts

`default_inbound` and `vymalo_inbound` read the file parts of a message (`src/files_in.rs`): a `raw` part that is a PNG, JPEG, GIF or WebP (by its bytes) goes in the payload's `images` (`{name, mediaType, data}`), at most `MAX_INBOUND_IMAGES` (4) and `MAX_INBOUND_IMAGE_BYTES` (2 MiB) a message, the inbox being in the run's durable state; past either, or any other `raw` part, or a `url` part, it is **one line of the text** (`[image not shown: ...]`, `[attached: report.pdf (pdf, 84.0 KiB); only images are read]`, `[linked: <url>]`). **A link is never fetched.** A message that is only a picture is accepted; one with no text and no image is still `invalid params`, but **a message whose only part is a file that is not a picture** (a PDF), which was `invalid params` too, is now a message of one line, `[attached: ...; only images are read]`. A name is a file name before a line quotes it (`adam_runtime::safe_file_name`: letters, digits, `.`, `_`, `-`, every other character `_`, at most 64) and a type is a `type/subtype` token. Every line is built by `adam_runtime::SystemLine`, and a reader of the person's words skips them (`is_system_line`). A **data part** is one marked line, `[data <media type>: <JSON>]` (`SystemLine::Data`), in place of the raw JSON: the JSON is on one line, at most `MAX_DATA_LINE_BYTES` (4 KiB) of it, cut with `...`, and the media type is the part's own cleaned to `type/subtype` (`application/json` when it names none). A title or a field inside it cannot pose as the person's words or an instruction, and a reader of the person's words skips the line. A data part of `application/vnd.vymalo.file-ref+json` (`file-refs/v1`) is never a data line: a valid reference (`fileId` `file-<thread>-<sha256>`, `mediaType`, `size` as a JSON number that may read `2048.0`, `filename?`) of a type in `adam_a2a::FILE_INPUT_TYPES` goes in the payload's `files`, at most `MAX_INBOUND_FILE_REFS` (10) a message, and the agent loop makes a file part of it (a message of only references is a message); another type or an eleventh is an `[attached: ...]` line, and a **malformed reference refuses the message** (`invalid params`, naming the member and never its value). The id is never quoted. The caps equal `adam-llm-agent`'s (a test holds them). The picture of it, with the states, is in [the A2A server](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#images-in).

## `start.config.sessionSend` (session messaging, card C11)

`parse_config` (`src/child_sessions.rs`) reads `sessionSend` as a **boolean**: the person's switch on
a session's `session_send` tool (`adam_llm_agent::SessionSend`), set when the session starts. `false`
refuses the send, absent and `true` allow it. A number or a string is `InvalidParams` naming
`start.config.sessionSend`. It is the one option a helper's card entry does not list: a boolean is
neither of the contract's two forms (a range of whole numbers, a set of names). `SessionPatch` does
not carry it, so an edit cannot change it. Tests: `child_sessions::tests::a_session_send_switch_is_a_boolean`.

## Question sets (`questions/v1`)

A run parked on a question whose interface (`pending_wait.ui`) is a question set (an object with a non-empty
`questions`, what `adam-ui`'s `questions` tool stores) reads as `input-required` with two parts in its status
message: the question's text, and a data part of `application/vnd.vymalo.questions+json` holding the set (the
status key and the message id follow the set's digest, so another set is another status). A data part of
`application/vnd.vymalo.questions-answer+json` in an inbound message goes, as it came, in the payload's
`questionsAnswer` (`PAYLOAD_QUESTIONS_ANSWER`; over 16 KiB it is `{"oversize": true}`, more than one part adds
`answerParts`), and the tool that asked reads it. A message that is only an answer is a message. A line of a
person's words that starts as the summary of an answer (`ANSWER_HEAD`, `The person answered your questions`)
is marked `(typed) `, so that only a tool's own summary reads as an answer (`answered_set(line)` reads the set
a summary is for). A2UI actions are the generic `The person used the interface: ...` line: no surface is a
form's any more.

## Listing tasks

## Listing tasks

`TaskBackend::list` is one indexed read per page of the run store (`Store::list_runs`, `count_runs`), scoped to
`<subject>:` (an owner's whole namespace, or exactly `<subject>:<context>` for a `contextId`; a `:` in a subject is escaped, so
no subject's namespace is a prefix of another's), ordered by last update, newest first, id breaking ties, and continued by the
`PageToken` of `adam-a2a` (the position of the last task; never an offset). The A2A state is derived, not stored (`failed` and
`canceled` are both a failed run, `submitted` and `working` both a runnable one), so a `status` filter narrows by the run
statuses its state can come from and each candidate is kept only if its state is the one asked for, reading
at most `MAX_SCAN` (500) runs per page: a rare filter returns a short page and a token that continues. A candidate is built
from the record the listing returned (`adam_runtime::view_from_record`), not read again: the state is already in it, and the
lease is read only for a runnable run at version 1, the one row whose task state can still turn from `submitted` to
`working` because a worker claimed it. A 50-task page is one count, one page and one lease read per runnable run at version 1
(submitted, or claimed and still at version 1).
**`totalSize` is exact for
no status filter and for `completed`, and an upper bound for the other states.** A run of another agent in the same store, an
unreadable record and a record whose conversation id has no subject are not listed.

## A run parked on the model

A run whose model call was refused under a provider that parks ([ADR 0067](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0067-a-model-call-through-an-injector-names-its-run-and-a-refusal-parks-the-run.md))
keeps its conversation and waits to make the call again (`adam-llm-agent`, *A run parked on the model*). Its task reads
`state.model_wait` (`src/model_park.rs`):

| The park | Task |
|---|---|
| a refusal of status 401 or 403, timer or not | `auth-required`, the reason as the status message |
| until woken | `input-required`, the reason as the message (also `default_prompt`'s last fallback; a host's `PromptFn` does not hide it) |
| on a timer | `working`, the reason as the status message |
| on a **busy model** (the gateway answered `429` with a `Retry-After`; `state.model_wait.busy`) | `working`, the reason `busy, you're in the queue` as the status message, and on that message the metadata `adam.wait: "model_busy"` and `adam.retry_after_secs` (the wait the gateway asked, in whole seconds; `WAIT_METADATA_KEY`, `WAIT_MODEL_BUSY`, `RETRY_AFTER_METADATA_KEY` of `adam-a2a`). The metadata is gone once the model answers, and a busy wait is a timer park like any other, so a message or a resume reaches it too |

A run that **waits on a child parked on the model** is parked on the model for this purpose (ADR 0067 decision 5): its
task reads the copy of the child's wait (`/pending_wait/model_wait`, what `adam-llm-agent` keeps), so it is
`input-required` with the child's reason when the child waits until woken, and `working` with it when the child is on a
timer. A child's refusal of status 401 or 403 is **never** `auth-required` on the root: the gateway refused the child's
call, not the root's.

`ListTasks` returns them by those states. A message with the `taskId` of a parked task is delivered, timer or not. A message
whose metadata holds `adam.resume: true` (`RESUME_METADATA_KEY`) is a **resume**, read before the inbound function, so it
may have no text: it delivers a wake-up of kind `adam.resume` that the loop drops, adding nothing. A message or a resume
to a run that waits on a parked child is delivered the same way: the loop sends the child one resume, and the words of a
message stay at the root. A task that is not parked on the model (asking, working, finished, canceled, or waiting on a
child that is not parked) refuses it with `InvalidParams` `NOT_PARKED` and nothing is written; a resume names its
`taskId`. A round of a child session is resumed the same way. The contract is
[`docs/reference/a2a-server.md`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#a-run-parked-on-the-model). Tests: `tests/model_park.rs`
(the three states and their messages, the list filter, a message to a timer park on `working` and `auth-required`, a textless
resume through the backend and over HTTP with no part, a task waiting on a parked child (its reason, a resume and a message
accepted, a resume after the child finished refused), the refusals with -32602 and nothing written, cancel) and the unit
tests of `src/convert.rs` (`a_park_on_the_model_says_its_state_and_its_reason`, `a_busy_model_is_working_with_the_wait_in_the_status_metadata`) and `src/model_park.rs`.

## Push notifications

The configs and each one's delivery progress are kept by the `Store` (`push_put`, `push_list`, `push_delete`,
`push_claim_due`, `push_commit`: see [`adam-core`](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-core/README.md#push-configurations)), and `StorePushStore` maps the
`adam_a2a::push::PushStore` port onto them (`TaskPushNotificationConfig` and `PushCursor` as the store's opaque JSON; the agent
name scopes the claims, so two agents sharing a database never deliver each other's). A stored config that cannot be read is
given up on (`GaveUp`, "the stored configuration cannot be read") and never returned; a cursor that cannot be read starts
over (at least once). Run `PushSupport::new(Arc::new(backend.push_store()), policy).deliverer(Arc::new(backend), options)`
beside the server (`adam-service` does, in the control plane). The mechanism, the guarantees and the lifecycle are in
[`adam-a2a`](../adam-a2a/README.md) and [ADR 0030](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0030-a2a-push-notifications-list-tasks-extended-card-signatures.md).

## Usage: the urgency of a call (ADR 0098)

A `usage/v1` call report has an optional `urgency` member when the call asked for more than an interactive stream: `asked`,
the `mechanism` that served it, and `note` (`served`, `cause`) only when adam ran it more immediately, so dearer, than asked.
The words are `Urgency::as_str`, `Mechanism::as_str` and `Downgrade::as_str`, so a variant added to those enums reaches the
wire with no change here. An interactive call has no member and its report is the one it always was. The member is additive
(the extension URI stays `usage/v1`; a reader that names the members it knows ignores it). Tests: `src/usage.rs`
(`an_interactive_call_has_no_urgency_member_*`, `a_downgraded_call_says_the_note_*`, `the_event_round_trips_*`).

## Usage: the billing id of a call

A `usage/v1` call report has an optional `billingId` member: the model gateway's `billing_id` for the call, an opaque string of
at most 128 bytes. It is there only when the gateway sent one (a call that was not debited has none, and the key is left out,
never `null`). The task's `totals` never carry it: a total is a sum of calls and has no one debit. The member is additive, as
`urgency` is. Test: `src/usage.rs` `a_call_report_carries_the_billing_id_only_when_there_is_one`.

## Usage: the response id of a call

A `usage/v1` call report has an optional `responseId` member beside `billingId`: the id the provider gave the model response
of the call (`resp_...`), an opaque string of at most 128 bytes. A client names it to the model gateway to read the call's
context breakdown (`GET /openai/v1/responses/{id}/context`). It is there only when the call's wire stores the response (the
Responses wire); chat completions and Anthropic calls have none, and the key is left out, never `null`, never invented. A
summary call of a compaction has none. The task's `totals` never carry it. The member is additive. `adam-runtime`'s
`UsageEvent::response_id` holds it (`with_response_id`). Test: `src/usage.rs`
`a_call_report_carries_the_response_id_only_when_there_is_one`.

## The prompt statement (`prompt-statement/v1`)

A message that activated the extension may carry `{"user": "<envelope>", "binding": "<preimage>"}` in its metadata (both
required; the old shape with a `statement` member is refused, ADR 0104). The run keeps the pair, a steer or a new message
of the task that brings one replaces it, and every model call of the run sends it as `Prompt-User-Signature` and
`Prompt-Binding`. Tests: `tests/prompt_statement.rs`. The entry and its refusals:
[Extensions](../../docs/reference/extensions.md#the-prompt-statement-entry).

## Who the person is (`identity/v1`)

With `RuntimeTaskBackend::with_person_gate` (a gate of [`adam-person`](../adam-person/README.md) whose mode is not `off`), every
message to the agent is checked for who it was sent for **before anything is written**. A message that activated the
extension and carries a bad assertion is `invalid params`, in every mode. So is a message with no assertion when the mode is
`required`, and one that did not activate the extension in that mode. Keys that cannot be had are `unavailable`, which a
client retries: the backend never serves a message it could not check. The facts of a good assertion, `{"sub", "links"?}`,
are the context key `CONTEXT_VERIFIED_PERSON` (`vymalo.verifiedPerson`, a protected key of the loop; `verified_person`
reads it). The newest message wins, and a message with no assertion, in `optional` mode, clears it. The assertion itself
is never stored, logged or put in a context. A message to a task of another person is refused and delivers nothing, and a
referenced task of another person is not continued. A message to a child session is checked, and the child's run does not
take the facts yet. With the mode `off` or no gate the run's context is as it was. Tests: `tests/identity.rs`. The entry and
its checks: [Extensions](../../docs/reference/extensions.md#the-identity-entry).

## Schedules (`schedules/v1`)

`RuntimeTaskBackend::with_schedules(Schedules::new(runtime, agent, OwnedLimits))` serves it; the card must list
`ExtensionConfig::schedules(&schedules.info())`. A message that activates the extension and carries
`metadata[URI] = {"op": "create" | "list" | "delete", ...}` starts no run: the answer is a `completed` task (not stored)
with a `schedules` artifact. A call the backend cannot honour (setting off, extension not activated, anonymous caller) is
`InvalidParams`, never a message to the agent. The runtime needs `adam_schedule::SchedulerAgent::new(agent)` registered.
Tests: `tests/schedules.rs`. This crate now depends on `adam-schedule`.

## The effort of a picked model (`model-pick/v1` and `reasoning/v1`)

A message that activates both extensions names a model and an effort. The effort is read against the
levels the card lists for the **picked** model (`efforts` beside its choice, from its profile's
`reasoningEfforts`), not the agent's own, because the picked model answers. A pick whose model lists no
level keeps the agent's own levels, as before. The card also names the agent's own model as
`params.defaultModel`; it is not a pick, and naming it is still `model_not_offered`. Test:
`tests/model_pick.rs` `an_effort_with_a_pick_is_read_against_the_picked_models_levels`.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md):

- [API at a glance](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#api-at-a-glance)
- [Child sessions (`child-sessions/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#child-sessions-child-sessionsv1)
- [Steering a running task](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#steering-a-running-task)
- [Continuing a task](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#continuing-a-task)
- [A screen as the sender](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#a-screen-as-the-sender)
- [Steps](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#steps)
- [Streamed text](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#streamed-text)
- [Usage](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#usage)
- [The access tier](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#the-access-tier)
- [Modes (`agent-mode/v1`)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#modes-agent-modev1)
- [The model a message picks](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#the-model-a-message-picks)
- [The reasoning effort](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#the-reasoning-effort)
- [The prompt statement](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#the-prompt-statement)
- [The interface language](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#the-interface-language)
- [Custom events](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#custom-events)
- [Commands](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#commands)
- [Stable ids](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#stable-ids)
- [Errors](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#errors)
- [Features and environment](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#features-and-environment)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#tests)
- [See also](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-a2a-runtime/README.md#see-also)

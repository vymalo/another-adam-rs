# adam-runtime

The durable agent-loop runtime: a run state machine, journaled side effects,
leases, retries and workers.

## Where it sits

The core of the framework. It depends on [`adam-core`](../adam-core/README.md)
for the store (`DynStore`), on `adam-model` for the token counts of a call and
on [`adam-session-link`](../adam-session-link/README.md) for the session-message
hook: the store, the event sink and the clock are swappable behind traits. Agents implement `Agent` and become durable; the runtime
commits every transition with a compare-and-swap on the run's version, so a
worker that dies loses nothing. Consumers:
[`adam-llm-agent`](../adam-llm-agent/README.md) (an `Agent` for model/tool
loops) and [`adam-a2a-runtime`](../adam-a2a-runtime/README.md) (serves runs
over A2A).

## A session's configuration

`SessionConfig` ([ADR 0054]) is the set of options a round of a session narrows the folder with. It is
`#[non_exhaustive]`, serialises camelCase (the wire's `start.config` and the journal's header), and
`SessionBounds::admit` checks each option against the bounds. **`SessionConfig` is `PartialEq`, not
`Eq`**: its `temperature` is an `f32`, and a float has no total equality. `SessionHeader` and
`SessionEditRequest`, which carry a config, are `PartialEq` too. `admit` checks a temperature's
*shape* only; the range is a fact of the alias's profile and is refused at the next model call.
`sessionSend` is the person's boolean switch on a session's `session_send` tool (session messaging,
card C11): `false` refuses, absent and `true` allow it. `admit` does not range a boolean, and
`SessionPatch` does not carry it, so an edit cannot change it — it is set when the session starts.

[ADR 0054]: https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0054-a-child-session-can-be-configured-within-what-its-folder-allows.md

## A message that arrives while a run finishes

A message delivered while a transition runs is not in the `Ctx` inbox of that transition: the next transition
reads it, and a `Park` that was returned meanwhile is woken by it. A `Done` is different: it ends the run, and
the message would stay unread in a run that is over. An agent that must not do that (the `steer/v1` agents of
`adam-llm-agent`, which promise an accepted message is never lost) calls `Ctx::reopen_on_arrival()` in the
transition. Then, **in the commit itself** (a compare-and-set on the record, which a delivery changes, so no
message can slip in between a check and the commit), a `Done` committed with a message that arrived meanwhile
is committed as a `Continue`: the run stays runnable with the state the `Done` carried, its output is dropped,
and the next transition reads the message before the agent can finish again. `Fail`, `Park` and `Continue` are
committed as always, and a transition that did not call it is committed as before. The agent promises that its
next `step` reads the inbox and that stepping it again after a `Done` is harmless. `Ctx::arrived()` is the live
(not journaled) count of the messages that came during the transition, for an agent that wants to answer them
in the same step instead of finishing and being reopened. Neither counts a child's `adam.run.finished` notice
(*Child runs*): a run that finishes has settled its waits, and the same notice a moment later is refused, so a
notice that races a parent's timer does not cost the parent another turn (a parked run is still woken by it).
Nor does either count **a copy of a message the run has read**: a sender whose delivery was not acknowledged
delivers the same message again under the same id, and an agent that tells the transition which ids it has read
(`Ctx::read_already(&ids)`, which `adam-llm-agent` does with the ids its state remembers) is not given a turn
with nothing new to answer. The copy stays in the inbox, where the next transition drops it.
Tests: `a_done_that_asked_to_reopen_goes_on_when_a_message_arrived`,
`a_done_that_asked_to_reopen_finishes_when_nothing_arrived`, `a_done_that_did_not_ask_finishes_past_a_message`,
`a_childs_notice_that_lands_while_a_run_finishes_does_not_reopen_it` and
`a_message_beside_a_childs_notice_still_reopens_the_run`, on every store of the suite.

## Session messaging (card C11)

One session of a person can send a message to another of their sessions through
[`adam_session_link`](../adam-session-link/README.md). This crate is the receiving end:

* `SESSION_MESSAGE_KIND` (`session.message`) is the inbox kind, and `session_message_inbound` builds
  the item: the message's own id, and its words under `text` behind one line that names the sending
  session, so the loop reads it as a user message and the model knows whose words they are.
* `SESSION_DELIVERY_FAILED_KIND` (`session.delivery_failed`) is the notice a sender's own inbox gets
  when a send failed after the call that asked for it was gone; `delivery_failed_inbound` builds it
  from `adam_session_link::DeliveryFailed`.
* `SessionInbox::new(runtime, link)` delivers one session's messages: `serve(me, target)` takes the
  link's stream for `me`, delivers each message into the run `target` answers (the run that serves
  the session **now**), and acks the sender after the commit. A session with no run is refused as
  `not_delivered`: **a session message never starts a run**, because that would touch ADR-0033's
  closed `src` set and the person envelope. `notify_failed(run, notice)` is the failure notice.
* `Runtime::deliver_once` is the delivery it uses: the runtime does not deduplicate `Inbound` in
  general, and this one drops an item whose id the run's inbox already holds. Once the run has read
  the message, the agent's own read ids (`adam-llm-agent`) drop a repeat, and the link's id table
  drops it before the runtime is reached.

Tests: `tests/session_messages.rs` (a delivery, a repeat, a refused session, the notice, a notice
for a run that is gone) and `a_session_send_switch_round_trips_as_camel_case` in `src/session.rs`.

## Starting without stepping

Starting a run needs only a name and the initial state; stepping it needs the
whole agent, which usually holds a model, credentials and a sandbox. A process
that only accepts requests (an A2A front) registers an `AgentStarter` with
`RuntimeBuilder::starter` and holds none of those. A worker registers the
`Agent` under the same name and steps what the front started, over the same
store.

* `start`, `start_with_id` and their continuing variants work for both kinds of registration, and an
  unknown name is still `UnknownAgent`.
* `run_worker` claims only the names registered with `.agent(..)`. A runtime
  with starters only warns once and claims nothing, so a run of a
  starter-only name stays `Runnable` until a worker with the agent takes it.
* The last registration of a name wins, whichever kind it is, with a warning.
* `starter.init` must return the state the agent of that name decodes; the
  runtime stores it as JSON and cannot check the types agree across
  processes. A mismatch starts the run, then fails it as permanent on the
  worker's first step, with an error that names the agent and points at the
  starter. `adam_llm_agent::LlmStarter` is the starter of an `LlmAgent`, and
  `adam_coder::CoderStarter` that of the coder agent.

```rust
let runtime = Runtime::builder(store)   // store: adam_core::DynStore
    .starter(MyStarter)                 // MyStarter: impl AgentStarter
    .build();
let run = runtime.start("my-agent", inbound, None).await?;
// a worker process: Runtime::builder(store).agent(MyAgent)...run_worker(..)
```

## Continuing another run

A new task in a conversation that already finished one should remember it. The runtime does not know
what of an agent's state is worth carrying, so the agent decides:

* `Agent::init_continuing(input, prior, prior_run)` and `AgentStarter::init_continuing(..)` return the
  first state of a run that continues run `prior_run`, whose last committed state is `prior`. The default
  ignores both and returns `init(input)`, so an agent that does not override it is unchanged. **A wrapper
  that delegates `init` to another agent must delegate `init_continuing` too**, or the continuation stops
  at the wrapper.
* `RunStarter::start_owned_firing(id, agent, input, conversation)` (from `Ctx::run_starter`) starts a root run in a conversation a person owns, `<subject>:schedule/...` only (`OWNED_FIRING_CONTEXT_PREFIX`): the firing of a schedule that person made (`adam-schedule`). `RuntimeBuilder::is_registered(name)` says whether a name is registered.
* `Runtime::start_with_id_continuing(run, agent, input, conversation, prior)` is `start_with_id` for such
  a run (idempotent: `true` if created, `false` if `run` already existed, which it finds out **first**, before
  the prior is read or `init_continuing` runs, so a repeat works when the prior is gone), and
  `Runtime::start_continuing(agent, input, conversation, prior)` is `start` for one (it delivers to the
  conversation's open run if there is one, and then does not read `prior`). The prior state is read with
  `Store::load_run` (so every store works, and no store method was added) and decoded as the registered
  `State`, which is why a front process that registered only the `AgentStarter` can do it.
* **Checked:** `prior` exists (`RuntimeError::NotFound`) and is a run of `agent` (`RuntimeError::WrongAgent`,
  class `Invalid`, so its state is this agent's; its text names the run, and `adam-a2a-runtime` never shows it
  to a client). **Not checked:** whether the caller may continue it (same owner, same conversation):
  the runtime has no owners, and `adam-a2a-runtime` checks that before it calls. Its status does not
  matter; an agent that continues an unfinished run copes with a half-done turn.
* A `prior` state that does not decode as the agent's state is not an error: the run starts as `init`
  says, and a warning says so (the decoder's kind of error, never its text, which can quote the
  conversation).

The A2A side of this (`referenceTaskIds`) is in
[`adam-a2a-runtime`](../adam-a2a-runtime/README.md), and the decision in
[ADR 0003](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0003-a-new-task-continues-the-task-it-references.md).

## Usage events carry the urgency of the call

`UsageEvent::urgency` is `Option<CallUrgency>` (`asked`, `mechanism`, `note`; built with `UsageEvent::with_urgency`),
`None` for an interactive call, and left out of the JSON then, so a stored or notified event of an older build reads as none.
`UsageEvent::usage.tools_bytes` and `tools_tokens` (an estimate) are the size of the tool list the call sent, from `ModelRequest::tools_size`: a host cannot see the tools a lean agent sends. A total keeps none.

`UsageEvent` is `#[non_exhaustive]`: no caller breaks.

`UsageEvent::response_id` is `Option<String>` (built with `UsageEvent::with_response_id`): the provider's id of the response to
the call, when the wire stored one, so a client can read the call's context breakdown from the model gateway. `None` otherwise,
and left out of the JSON then, so an event of an older build reads as none.

## Metrics (ANR-1449)

One family, emitted at the commit: **`adam.runs`**, a counter of committed transitions, whose only label is
`state` — one of `runnable`, `parked`, `done`, `failed`, from [`adam_otel::labels::RunState`](../adam-otel/README.md).
The state is mapped by an exhaustive `match`, so a state added to the store does not compile here until it has a
label, and the instrument cannot carry a run id, a conversation or an amount: the label is an enum value, not a
string a caller chose.

Off with the rest: the instruments come from `opentelemetry::global::meter`, which answers a no-op meter in a
process where `adam_otel::init` found no endpoint (ADR 0075), so a deployment without one pays nothing. The test
asserts the emitted attribute set is exactly `state` — it fails the moment a second label is added, which is how the
"no id, token or amount" rule is kept.

## Files sent by reference

`Artifact::upload_ref` is a file that went to the bucket (`uploads/v1`): no bytes, the id the orchestrator issued; `Artifact::by_reference_line()` is the line the model reads for it (name and type, never the id). `ReceivedFiles::plan(claimed, bytes)` names a file as `share` would (the checked media type and `<stem>-<hash>.<ext>`), `admit_upload` counts one more file of the result (a file by reference holds no bytes, so the run's byte budget does not apply) and `share_upload(artifact)` keeps it. Additive; nothing existing changes.

## Features and environment

No Cargo features, no environment variables at runtime.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md):

- [API at a glance](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#api-at-a-glance)
- [The head and the body (the contract release)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#the-head-and-the-body-the-contract-release)
- [Child runs](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#child-runs)
- [A late subscriber](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#a-late-subscriber)
- [Steps](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#steps)
- [Streamed text](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#streamed-text)
- [Usage](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#usage)
- [Signed heads](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#signed-heads)
- [Several processes](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#several-processes)
- [Pinning runs to a worker](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#pinning-runs-to-a-worker)
- [Runs the worker is stepping](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#runs-the-worker-is-stepping)
- [Runs the worker refused for their epoch](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#runs-the-worker-refused-for-their-epoch)
- [Errors](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#errors)
- [Retries per step](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#retries-per-step)
- [Steps that run at the same time](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#steps-that-run-at-the-same-time)
- [Tests](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#tests)
- [See also](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/crates/adam-runtime/README.md#see-also)

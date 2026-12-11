# Child runs and remote tasks

A subagent is a run started by a tool of another run: `subagent_start`, since [ADR 0089](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0089-every-child-is-a-session-and-the-one-shot-subagent-tool-goes.md)
slice C4 the only one the assembly offers (no tool is named after a subagent). This page is the full design of the runtime half:
the local case, the remote (A2A) case, every failure interleaving and what the design does about it,
and what the design refuses. The picture is in [Architecture](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/architecture.md#child-runs); how a
folder declares subagents is in [Agent files](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/agent-files.md#subagents-at-run-time).

Code: `crates/adam-runtime` (`start_child`, `child_status`, `child_look`, `resume_child`, the notices), `crates/adam-llm-agent`
(`pending_wait`, `AwaitRun`, `AwaitRemote`, `AwaitSession`, the session tools), `crates/adam-assembly` (the roster of the
session tools, `RemoteRoundAgent`).

Every interleaving below has a test that makes it happen. The test of each row, and how the tests hold a step
or move the clock: [child runs, for agents](../../.agents/docs/reference/child-runs.md).

## On this page

* [A local child](#a-local-child)
* [Failure interleavings](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md#failure-interleavings)
* [Cancel cascades and time limits](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md#cancel-cascades-and-time-limits)
* [Sessions (ADR 0045, slices 1 to 4)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md#sessions-adr-0045-slices-1-to-4)
* [A child that asks the person](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md#a-child-that-asks-the-person)
* [Remote sessions](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md#remote-sessions)
* [Remote tasks: the same wait without a message](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md#remote-tasks-the-same-wait-without-a-message) (a tool of your own)

## A local child

* **The child id is derived.** `child_run_id(parent, key)` is a UUID (version 8) from a SHA-256 over the
  parent id and the key, the same way the A2A adapter derives task ids. `ToolCtx::child_run_id()` is that
  for the current tool call. A tool that runs again, after a crash, a lost lease or a transient retry, asks
  for the same child, and `start_child` (which is `start_with_id` plus the parent) answers `false` and
  leaves the first one alone. The only side effects of the tool are that creation and reads.
* **The message is a hint, the timer is the guarantee.** The runtime sends the message after the child's
  commit, in the worker that made it. It cannot be part of that commit (the store commits one run at a
  time), so a crash or a store error in between loses it, and so does a commit whose acknowledgement is lost
  (the worker then believes the commit failed and sends nothing). The parent therefore keeps a timer for
  every wait on a child, except one parked on the model until it is woken ([below](#a-park-on-the-model)):
  `LlmAgentBuilder::wait_poll` (60 s by default) bounds how late it can be, and each wake without the
  message is one `load_run`. A failed send is logged at `warn`; a parent that is finished or gone is logged
  at `debug` and is not an error. The exception is safe because such a child cannot finish on its own — but
  it can still be **cancelled or woken from outside its parent's step** (a cancel by id, a delivery to the
  child), and then the notice is the only path to the parent: one lost leaves the root `input-required` with
  a stale reason until a message or a resume arrives, which wakes it, re-reads the child and settles it.
* **A park is a second notice.** A child that parks sends `adam.child.parked` after its own commit (never from
  the runtime's own look at a parked child, which parks it again without stepping it), with the child's run id
  as its id and no payload. The parent reads what the child waits on from its record (`Ctx::child_look`) and
  keeps it beside its pending child (`PendingRun::model_wait`); a child parked on the model **until woken**
  makes the parent wait with no timer, as a question does, and a child on a timer keeps the parent's 60 s look.
  The notice, the copy, the park and the forwarded resume are [below](#a-park-on-the-model).
* **The message is deduplicated by its id.** `Inbound::id` is the child's run id. The `LlmAgent` matches it
  to the run it waits for, uses it once (the wait is cleared in the same commit that consumes it) and drops
  every other: copies of a message already used, a message for a run it does not wait for, one that does not
  parse, one whose status is not final. Such messages are never read as user text.
* **The answer.** A finished child's `output.text` (what an `LlmAgent` child ends with), else its output as
  JSON, is the tool result. A `Failed` child, a cancelled one (`cancelled: <reason>`), one whose state cannot
  be read and one that was purged are an error result (`the run failed: <why>`): the model sees it and the
  run goes on. Nothing in the parent fails because a child did.
* **Who may be asked about.** `Ctx::child_status` answers only for children of the calling run. An id that
  belongs to a run of another parent (or to none) is a permanent error, so an agent cannot read the results
  of unrelated runs, and a derived id that collided with a stranger's run would fail loudly and not answer
  with the stranger's output.
* **`Conversation::pending_wait`** is what the parent is parked on: a `Question` for the user (this field was
  `pending_question`, and state stored under that name still loads) or a `Run` for a child. A2A reads a run
  parked on a timer as `working` and only a run parked with no timer as `input-required`, so a parent waiting
  for a child is `working` — unless the child waits until it is woken, in which case the parent waits with no
  timer too and reads `input-required` with the child's reason (below).

### A park on the model

A child run's model call can park it ([ADR 0067](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0067-a-model-call-through-an-injector-names-its-run-and-a-refusal-parks-the-run.md)
decisions 4 and 5, [the A2A contract](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#a-run-parked-on-the-model)). The parent shows the wait and
wakes the child through itself:

* **The notice.** The child sends `adam.child.parked` after its own park commit (never from the runtime's look
  at a parked child, which parks it again without stepping it). Its id is the child's run id and its payload is
  not read: the parent reads the child's record instead, in one read (`Ctx::child_look`).
* **The copy.** The parent keeps the wait it read beside its pending child (`PendingRun::model_wait`): the
  child's own, or the copy the child keeps of its own child, so a grandchild is shown one level at a time. It
  is in the head, so a front reads the reason at `/pending_wait/model_wait`; the copy is cleared when the
  parent forwards a resume and rewritten at the next look.
* **The park.** A child that waits until it is woken makes the parent wait with **no timer**, as the parent
  waits on a question: such a child cannot finish on its own, so a timer would only re-read "still parked", and a
  message to the root reaches its inbox anyway. A child on a timer keeps the parent's `wait_poll` look (60 s),
  which is what a lost notice of the child's end falls back on.
* **The resume.** A message or a resume to a run that waits on a parked child sends that child one
  `adam.resume` (`Ctx::resume_child`, which wakes only the caller's children), under an id derived from the
  waking message's id and the child's run id: a step that runs again writes the same one, and the child drops a
  copy it has read (`read_ids`), so a replayed forward is no second call. **Only a resume goes down, never text**:
  a message's words stay at the parent, behind the call the child answers. Each level forwards to its own pending
  child.
* **401 and 403 are the child's.** The root's task is `working` with the reason when the child is on a timer,
  never `auth-required`: the gateway refused the child's call, not the root's.
* **The coder's commands.** An until-woken park, the run's own or a child's it waits on, ends the coder's
  background commands as a question does; a timer park keeps them, bounded by `MODEL_PARK_LIMIT`.

## Known gaps

Three behaviours are real today and not fixed. Each is checked against the code (2026-12-11).

* **A pinned run can be stranded.** With `ClaimScope::Pinned` (the workspace placements `affinity` and `isolated`), a run
  stays with the worker that first claimed it, and nothing clears that owner. A child run is pinned like any other. If its
  worker never comes back, no other worker steps the child, and its parent waits on it until a cancel or a time limit. Give
  such a worker a stable `worker_id`, so a restart claims its runs again. The owner is described in
  [`adam-core`](../../crates/adam-core/README.md).
* **The calls of one turn that start or read a session run one after the other.** The loop runs calls in parallel only when
  their `access` allows it. The session tools (`subagent_start` and the rest) declare nothing, so each runs alone, and two
  `subagent_start` calls of one turn do not overlap. The children still run side by side once started.
* **A cancel does not reach a remote task that a tool of your own started.** A tool that returns `AwaitRemote` has only
  `poll_remote`, so cancelling its run stops the look and leaves the remote task running. A remote **session** is not
  affected: its run sends `CancelTask` when the round, the session or the parent is cancelled. A tool of your own should
  cancel its task in its own cleanup or give the task a time limit.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md):

- [Failure interleavings](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md#failure-interleavings)
- [Cancel cascades and time limits](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md#cancel-cascades-and-time-limits)
- [Sessions (ADR 0045, slices 1 to 4)](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md#sessions-adr-0045-slices-1-to-4)
- [A child that asks the person](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md#a-child-that-asks-the-person)
- [Remote sessions](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md#remote-sessions)
- [Remote tasks: the same wait without a message](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/child-runs.md#remote-tasks-the-same-wait-without-a-message)

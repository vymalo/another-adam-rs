# Approvals (2)

* **The state.** A run whose question is a hook's approval is `RunState::AwaitingApproval`, not `Waiting`: a typed
  answer runs the call only when it is a clear yes, so a host shows a yes and a no rather than a text box.
  `RunInfo::approval` is the `ApprovalRequest`: the `call_id` that `approve` names (and the call's step id,
  `tool:<call id>`), the `tool`, the hook's own `question`, and the `arguments` the call runs with once approved.
  `RunInfo::question` is the question as a person reads it in text. The engine reads it from the run's head
  (`Conversation::approval`, and the question it parks on, for the same call) on every `get`, `list`, `send` and the
  others, one more read of the store for a run that waits.
* **Nothing more than the step shows.** `arguments` is what the call's step input carries (`StepIo::shown_input`:
  scrubbed by the redactor of `EngineBuilder::step_io`, then cut to 4 KiB; `None` when the steps carry no input), and
  `question` (both of them) went through the same redactor. Without a redactor the arguments are shown as the model
  gave them, as the steps are: a host whose tools see secrets gives one.
* **The events.** `EngineEvent::ApprovalAsked(ApprovalRequest)` when the store shows the run waiting for it, once per

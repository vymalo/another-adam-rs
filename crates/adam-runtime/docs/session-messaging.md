# Session messaging (card C11)

One session of a person sends to another through [`adam_session_link`](../../adam-session-link/README.md). This crate
is the receiving end.

- `SESSION_MESSAGE_KIND` (`session.message`) is the inbox kind. `session_message_inbound` builds the item: the
  message's id, and its words under `text` behind a line naming the sending session.
- `SESSION_DELIVERY_FAILED_KIND` (`session.delivery_failed`) is the notice a sender's inbox gets when a send failed
  after its call was gone. `delivery_failed_inbound` builds it from `adam_session_link::DeliveryFailed`.
- `SessionInbox::new(runtime, link)`: `serve(me, target)` takes the link's stream for `me`, delivers each message into
  the run `target` answers (the run serving the session **now**), and acks the sender after the commit.
  `notify_failed(run, notice)` sends the failure notice.
- A session with no run is refused as `not_delivered`. **A session message never starts a run**: that would touch
  ADR 0033's closed `src` set and the person envelope.
- `Runtime::deliver_once` drops an item whose id the run's inbox holds. After the run reads it, the agent's read ids
  drop a repeat. Before the runtime, the link's id table does.

Tests: `tests/session_messages.rs`.

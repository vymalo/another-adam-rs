# Session messaging (card C11) (2)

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

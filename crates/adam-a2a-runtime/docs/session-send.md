# `start.config.sessionSend`

Session messaging, card C11. `parse_config` (`src/child_sessions.rs`) reads `sessionSend` as a **boolean**: the person's switch on a session's `session_send` tool (`adam_llm_agent::SessionSend`), set when the session starts.

- `false` refuses the send; absent and `true` allow it.
- A number or string is `InvalidParams` naming `start.config.sessionSend`.
- It is the one option a helper's card entry does not list: a boolean is neither of the contract's two forms (a range of whole numbers, a set of names).
- `SessionPatch` does not carry it, so an edit cannot change it.

Test: `child_sessions::tests::a_session_send_switch_is_a_boolean`.

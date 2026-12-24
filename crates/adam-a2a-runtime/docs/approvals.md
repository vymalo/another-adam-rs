# Approvals (`approvals/v1`)

The wire is in the [reference](../../../docs/reference/extensions/approvals.md). Nothing to configure: a backend serves it to
any request that activated the URI, which it can only do when the card lists `ExtensionConfig::approvals`
(`adam_ui::card_extensions` does).

- **What is shown** is decided once, by the loop, at the ask: `adam_llm_agent::ApprovalShown` in the run's state. This crate
  copies it to the status. A call without one stays in words.
- **The answer** is checked before delivery (`APPROVAL_NOT_WAITING`, `APPROVAL_PENDING`) and travels in the payload as
  `PAYLOAD_APPROVAL_ANSWER`. The loop checks the call id again when it reads it, so an answer that loses a race decides
  nothing.
- **A custom inbound function** cannot forge one: what it leaves under the two payload keys is taken out.

Tests: `tests/approvals.rs`.

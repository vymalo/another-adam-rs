# Prompt statement (`prompt-statement/v1`)

A message that activated it may carry `{"user": "<envelope>", "binding": "<preimage>"}` in metadata (both required; the old `statement` shape is refused, ADR 0104). The run keeps the pair; a steer or new message of the task that brings one replaces it. Every model call sends `Prompt-User-Signature` and `Prompt-Binding`. Tests: `tests/prompt_statement.rs`. Entry and refusals: [Extensions](../../../docs/reference/extensions.md#the-prompt-statement-entry).

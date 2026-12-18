# The check of a call on `/rpc` (5)

**Only the orchestrator stamps.** A call signed by kind `agent` never carries a user of its own: it is checked as in `envelope`
mode, whatever the setting. A signer of any other kind is refused in `stamp` mode. Every refusal happens before a task exists; an
envelope that is old is `prompt_expired` and one that is not valid `prompt_signature_invalid`, as the gateway says them.

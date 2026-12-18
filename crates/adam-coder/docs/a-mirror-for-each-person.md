# A mirror for each person

The `coder` profile of `adam-agent` signs as every profile does (ADR 0109): with `LEAF_SOURCE` set, the process holds
a leaf of its own in memory, `/readyz` follows it, and `MODEL_AUTH=leaf` signs each model call in process
([the settings and the wire](../../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications.md#the-processs-own-leaf-and-the-signature-of-a-model-call)).
The binary exits 78 on any `TURN_*` or `RUN_CERT_*` setting (env, or `signing.turn.*` and `run_cert.*` in the file), on every role,
naming it. Every model call also carries the person's `Prompt-User-Signature` and `Prompt-Binding` from the message's
`prompt-statement/v1` entry
([the calls](../../../docs/reference/environment/04-a2a-features-signing-traces-and-notifications.md#the-persons-signature)).

## A mirror for each person

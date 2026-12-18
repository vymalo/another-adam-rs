# Features and environment

adam signs no model call (the owner's decision of 2026-12-03). `PromptStatement { user, binding }` is the person's COSE
envelope and the base64url CBOR preimage of its payload, as the message brought them (`PromptStatement::new`; its
`Debug` hides both). `InjectedRun` sends them byte for byte on every call of the run as `Prompt-User-Signature` (at most
1,024 characters) and `Prompt-Binding` (at most 1,368 characters, 1 KiB decoded), beside `X-Run-Id`; a newer message's pair replaces the old one. The
gateway verifies; this crate checks only shape and size (`NotAPromptStatement` names the member, never its value).

## Features and environment

None.

## See also

[`adam-model-openai`](../../adam-model-openai/README.md),
[`adam-model-http`](../../adam-model-http/README.md) (what the wires share),
[`adam-model-testkit`](../../adam-model-testkit/README.md) (the suite every wire passes),
[`adam-llm-agent`](../../adam-llm-agent/README.md),
[`adam-error`](../../adam-error/README.md),
[root README](../../../README.md).

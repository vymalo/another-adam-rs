# Mixed batches: what a verifier checks

For the gateway in front of the model. [`adam-model-responses`](../../crates/adam-model-responses/README.md) can put the
`Bulk` calls of several runs in one OpenAI batch (ADR 0098, slice D11), **off unless a deployment turns it on**. This is the
contract the gateway implements to accept such a batch. The agent's side:
[the agent page](../../.agents/docs/reference/mixed-batches.md).

A gateway that implements it checks the three requests of a mixed batch. Poll, download and cancel go per run like any
call. *None of it is verified against a provider.* That OpenAI ignores the extra part is *unverified* (2026-12-03), so the gateway **must** remove `adam_manifest` before it forwards the upload.

![Upload, create, poll: what is checked at each request](mixed-batches/flow.svg)

- [How the client behaves](mixed-batches/client.md)
- [The upload: request and manifest](mixed-batches/upload.md)
- [The file and the checks](mixed-batches/checks.md)
- [Create, poll, download, cancel](mixed-batches/after-upload.md)

**Not protected.** A manifest binds *lines to runs*, not *runs to each other*. Runs of different persons or tenants can
share one batch, and the provider sees them together. Mix only runs that may share a provider job.

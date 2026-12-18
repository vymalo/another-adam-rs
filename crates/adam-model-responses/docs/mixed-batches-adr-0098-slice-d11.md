# Mixed batches (ADR 0098, slice D11)

**Expiry.** `JobPoll::Expired` is not an error: the run submits again one level more immediate
([`adam-llm-agent`](../../adam-llm-agent/README.md)). A line that ran in time is still its answer.

**The person's pair.** Every request above is `HttpEndpoint::request_at`: the credential provider sees each one's method and
URL, bound to the run in `JobScope`, so `InjectedRun` sends `X-Run-Id`, `Prompt-User-Signature` and `Prompt-Binding` with the
upload, the create, each poll, the download and the cancel. adam signs nothing. `tests/batch.rs` checks that each request names the run.

What was *verified* of OpenAI's batch API on 2026-12-03, and what is *unverified*: [the agent page](../../../.agents/docs/reference/openai-batch.md).

## Mixed batches (ADR 0098, slice D11)

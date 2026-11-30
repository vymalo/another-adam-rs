# 0098. A model call has an urgency, and each provider declares which urgencies it can serve

Status: **Accepted** (2026-11-29). The owner asked on 2026-11-29:

> *"Can we use batch APIs when we have multiple chats in parallel with streaming ?"*
>
> *"Ah? Did you checked in late 2026? Maybe the api changed"*
>
> *"What about the other providers ? Fireworks, deepinfra, DeepSeek,..."*
>
> *"We can use batch for memory refinement too (SIMemory and more) and also background processes."*
>
> *"We need a different support for each of the upstream provider"*

The design below was proposed to the owner and not rejected; the owner confirms the open questions at the end.
The evidence (`path:line` of today's code, the provider facts with their pages, the gates, what complicates the plan)
is the agent page: [0098, the evidence](../../.agents/docs/decisions/0098-a-model-call-has-an-urgency-and-each-provider-declares-which-urgencies-it-can-serve.md).
Names marked *proposed* are not final until their slice lands. Nothing is built.

## Answer

A person chatting is waiting, so their turn streams. Much of what an agent does is not waited on: refining
self-improvement memory, judging a lesson, a scheduled run, a benchmark, labelling for the training export. Providers
sell that work cheaper (half price on most batch APIs) if it can wait. Adam gets the discount by giving every model
call an **urgency**, and by asking each provider adapter what it can do for that urgency. A batch is **not** mixed into
a streaming chat: the chats keep streaming, and the work nobody waits on goes elsewhere.

## Context

What the providers offer, read from their pages on 2026-11-29 (*verified 2026-11-29*, source in the last column;
details and limits on the agent page):

| Provider | Cheaper way to wait | Discount | Window | Source |
|---|---|---|---|---|
| OpenAI | Batch (files, `/v1/responses` and `/v1/chat/completions`) | 50% | 24 h only | [batch guide](https://developers.openai.com/api/docs/guides/batch) |
| OpenAI | Background mode with `background_options.completion_window` `2h` or `8h` (`soonest` has no discount and can stream) | 30% and 40% below Standard | 2 h, 8 h | [background guide](https://developers.openai.com/api/docs/guides/background) |
| OpenAI | Flex: being wound down, "unavailable on GPT-6.2 Astra and GPT-6.2 Sol" and not added to future models | n/a | n/a | [flex guide](https://developers.openai.com/api/docs/guides/flex-processing) |
| Anthropic | Message Batches; no `stream`; stacks with prompt caching, best-effort hits | 50% | 24 h, most within 1 h | [batch processing](https://platform.claude.com/docs/en/build-with-claude/batch-processing) |
| DeepInfra | OpenAI-style files and batches, no `/v1/responses` yet; and `service_tier: "flex"` (waits up to 10 min, then runs or a 429 that is not billed) | 20% | 24 h | [batch](https://docs.deepinfra.com/batch/introduction), [flex](https://deepinfra.com/blog/flex-service-tier) |
| Fireworks | the batch API is **paused** (new jobs get 501); spot and flex tiers, spot may return 429 or 503 | 50% | none | [batch](https://docs.fireworks.ai/guides/batch-inference), [workloads](https://docs.fireworks.ai/guides/large-workloads) |
| DeepSeek | no batch API; **off-peak** rates, peak is 01:00-04:00 and 06:00-10:00 UTC on weekdays outside Chinese public holidays | 50% | the off-peak hours | [pricing](https://api-docs.deepseek.com/quick_start/pricing) |
| Together | its own batch API; the discount covers listed models, and only `whisper-large-v3` is listed | listed models only | 24 h, best effort | [batch](https://docs.together.ai/docs/batch-inference) |
| OpenRouter | its own batch API, requests inline, `/v1/chat/completions`, `/v1/responses` and `/v1/messages`, no streaming | none of its own: "You pay the price of the provider that runs the batch" | 24 h | [batch quickstart](https://openrouter.ai/docs/projects/docs/batch-quickstart) |
| Mistral, Gemini, Groq | batch at 50% for Mistral and Gemini; Groq's was a promotion that ended in April | *unverified* | *unverified* | third-party trackers only |

Two things follow. The mechanisms differ (a file, inline lines, a flag on one request, a clock), so one generic
"batch" would be wrong for most of them. And the facts move (Fireworks paused, OpenAI winding flex down), so the
support must be declared by each adapter and read at run time, never assumed.

Today every model call is `ModelClient::complete` or `stream`, and a run that cannot get an answer parks and makes the
same call again (ADR 0067). A run that waits for a task on another system parks and polls (`AwaitRemote`). Both
exist; this ADR joins them.

## Decision

1. **An urgency, a closed enum.** `Urgency` (*proposed*, in `adam-model`) has three variants and no `_` arm, so a
   fourth must fail to compile in every host (rule 3):

   | Urgency | Meaning | Mechanisms it may use |
   |---|---|---|
   | `Interactive` | someone waits; stream. Today's behaviour and the default | the stream |
   | `Deferred` | minutes to hours, one request, no file | OpenAI background `2h` or `8h`; a flex or spot tier; waiting for off-peak hours |
   | `Bulk` | up to 24 h, the run parks until polling sees the result | OpenAI Batch, Anthropic Message Batches, DeepInfra, Together, OpenRouter |

2. **Where it is set, most specific wins, with one floor.** A call (code says: the promotion reviewer's calls are
   `Bulk`), a run, an agent folder (`agent/` setting), a deployment default. **An interactive, person-facing turn is
   never deferred** by a folder or a deployment default: it needs that person's consent, carried by the request that
   starts the run. A deployment can also set a ceiling (*proposed* `MODEL_URGENCY_CEILING`), for one that wants no
   waiting anywhere, or no retention (below).

3. **Each client declares what it serves.** `ModelClient` gains two **provided** methods (so no implementer breaks):
   `serves(model) -> Serves` and `jobs() -> Option<&dyn ModelJobs>`. `Serves` lists the mechanisms with their limits:
   window, request and byte caps, the endpoints (DeepInfra batch has no `/v1/responses`), whether the provider keeps
   data and for how long, and whether a job can be found again by its key. The default serves `Interactive` only. A
   deployment names which upstream sits behind its gateway (*proposed* `MODEL_UPSTREAM`), because the gateway may not
   pass batch endpoints, `background` or `service_tier` through (open question 1).

4. **The fallback never defers silently and never hides a cost.** The pure function `resolve(urgency, serves,
   policy)` picks the mechanism. A call asks for an urgency; if the client cannot serve it, the call runs at the
   **nearest more immediate** level it can serve (`Bulk` to `Deferred` to `Interactive`), never at a lazier one than
   asked. Running more expensive than asked writes a log line and a note in the call's usage report (`served` beside
   `asked`). A deployment that wants bulk only sets the fallback to `fail`: the call is refused with class
   `Unsupported` and the run decides from that class.

5. **A job is journaled before the wait; a crash resumes polling.** The run journals its intent (the call's attempt
   id, `AttemptId::for_call`, is the provider's `custom_id` or key), submits, journals the **provider's job id**, and
   parks. The park is the ADR 0067 park with a poll step beside it, as `AwaitRemote` does with `poll:<call id>`: each
   wake asks the provider, and polling is the truth (rule 5). A webhook (`response.completed`) may only wake the run
   sooner. A replay finds the job id and polls; it never submits again. If the crash came between the provider
   accepting the job and the journal, the run looks the job up by its key where the provider allows it, and where it
   does not the result is **one possible duplicate job, logged and counted**: a duplicate costs money, never
   correctness.

6. **The result is the same `ModelResponse`.** A finished job maps to the `ModelResponse` and `Usage` a synchronous
   call returns, so nothing after the call knows. The usage report records the urgency served, the mechanism and the
   discount: the provider's own figure when it reports one, otherwise the multiplier the deployment configured (prices
   are the owner's and are never in the repository). A failed batch line maps to the class its status maps to
   today (429 is `RateLimited`, 5xx `Transient`, and so on). **An expired job** (the 24 h window passed) is not an
   error to the run: the urgency ladder takes it and submits again one level more immediate, recorded; only when the
   ladder is spent does it become a `Transient` error.

7. **Requests stay signed, and a batch may mix runs.** A submit, an upload and each poll are HTTP requests to the
   gateway and carry a signature and certificate chain like any model call (ADR 0086). The owner chose on 2026-11-29 to
   let one batch carry the lines of many runs, *"Mix runs"*, so fewer, larger batches are sent. The signature then binds
   the batch, not one run: the upload carries a **manifest** of its lines (each line's `custom_id`, which is the
   attempt id, its run id, and the hash of its exact body), and the batch-level signature covers the manifest. The
   verifier checks the manifest's signature, that every line's body matches its hash, and that every run named is one
   the signing process may call for; one bad line refuses the whole upload (fail closed, Rule 4). Each run still
   journals its own attempt id and the provider's job id, so a run's audit trail does not depend on the batch. A
   manifest is a change to the verifier's contract (ADR 0086), so it is its own slice (D11) and the first batches,
   until it lands, hold one run's lines.

8. **Retention is a policy, not a surprise.** OpenAI says "Background mode temporarily stores response data even when
   you set `store` to `false` or use Zero Data Retention" (*verified 2026-11-29*). Each mechanism says in `Serves`
   whether it retains data, and a deployment that forbids retention (*proposed* `MODEL_URGENCY_RETENTION=forbid`) never
   resolves to one that does.

9. **Caching.** The prefix rules of ADRs 0044 and 0066 and the wire rules of ADR 0097 are unchanged: a deferred
   request is built like an interactive one, so its prefix is the same. On Anthropic, the batch discount and prompt
   caching stack, and cache hits in a batch are best-effort (*verified 2026-11-29*), so the usage report records the
   cached tokens it got and nothing is promised.

10. **Who uses which, by default.**

    | Work | Urgency | Why |
    |---|---|---|
    | self-improvement memory refinement and lesson drafting (ADR 0081) | `Bulk` | nobody reads it before the next run |
    | the promotion pass reviewer (ADR 0096) | `Bulk` | a verdict can wait a day; an expired job is retried one level up |
    | a scheduled run's firing (ADR 0060) | `Deferred` | unattended; a folder can say `Interactive` |
    | benchmark and evaluation (ADR 0048) | per task | the bench measures both (slice D9) |
    | labelling for the training export (ADR 0087) | `Bulk` | the largest volume |
    | a chat turn | `Interactive` | someone waits |

```mermaid
sequenceDiagram
  participant R as Run (journal)
  participant U as resolve()
  participant C as ModelClient
  participant P as Provider
  R->>U: call, asked Bulk
  U->>C: serves(model)?
  C-->>U: batch, 24 h, one run per batch
  U-->>R: mechanism batch, served Bulk
  R->>R: journal intent (attempt id)
  R->>C: submit(custom_id = attempt id)
  C->>P: file, batch (signed)
  P-->>C: job id
  R->>R: journal job id, park on a timer
  loop each wake
    R->>C: poll(job id)
    C->>P: GET job (signed)
    P-->>C: running
  end
  C-->>R: done: ModelResponse, usage with discount
  Note over R,P: a crash after "journal job id" resumes at the loop, never at submit
```

## Slices

| Slice | What | Proof |
|---|---|---|
| D1 | `Urgency`, `Serves`, `resolve`, the fallback and the policy; settings read, anything else exit 78 | a table test of every urgency against every `Serves`; a compile-fail test for a missing arm; `fail` gives class `Unsupported`; the log line and the usage note exist |
| D2 | OpenAI background mode on the Responses wire (after W2 of 0097): `2h`, `8h`, poll, cancel | wiremock: `queued`, `in_progress`, `completed`; a dropped `soonest` stream resumes with `starting_after`; `2h` sends no `stream`; retention is declared |
| D3 | `ModelJobs`, the journaled park on a job, `model_jobs_conformance!` | a crash killed between submit and park never submits twice; a replay polls; a restart mid-wait resumes; cancel cancels the job |
| D4 | OpenAI Batch, one run per batch | a failed line gives its class; an expired batch resubmits one level up; the request signature covers upload and poll |
| D5 | Anthropic Message Batches (after W5 of 0097) | a thinking block survives; a cache hit is recorded, never required |
| D6 | DeepInfra, OpenRouter and Together adapters | each endpoint list is tested (DeepInfra refuses `/v1/responses` at `resolve`, not at the provider); Together's one listed model is data, not code |
| D7 | flex and spot: a 429 "no capacity" is transient | it retries within a budget, then falls back with the log line; a flex 429 is not billed in the report |
| D8 | off-peak scheduling: the next call waits for the window | the wake time is the run's due time (ADR 0060); peak hours are the deployment's setting, never built in |
| D9 | the bench measures cost and latency per mechanism | a table in the bench report, from the owner's configuration |
| D10 | the users above: memory, the reviewer, scheduled runs, export labelling | each default in a test; a folder overrides; an interactive turn is never deferred |
| D11 | a batch mixes runs: the upload's manifest and its batch-level signature (ADR 0086) | a line whose body does not match its hash refuses the whole upload; a run the signer may not call for refuses it; each run journals its own job id |

## Consequences

* The discount is real only where the upstream passes the endpoints through; the first deployment check is open
  question 1.
* A `Bulk` run takes up to a day. Its run page, the A2A task and the usage report say it is waiting on a provider job,
  and for how long.
* `ModelClient`'s new methods are provided, so no implementer breaks; the crate READMEs and the deployment reference
  gain the settings above.
* Every provider adapter now has a declared limit that a test can check, and a provider changing its terms is a
  one-place edit.

## Alternatives rejected

* **One generic batch for every provider.** The mechanisms differ: a file, inline lines, a request flag, a clock, a
  window of 2 h, 8 h or 24 h. A common denominator would drop the 30% and 40% windows and the off-peak rate.
* **Let the gateway decide silently.** A call would cost and wait differently from one day to the next with no record,
  and a person-facing turn could be deferred.
* **Resubmit on a crash.** It pays twice and may produce two answers; the job id is journaled and polling resumes.
* **Batch inside a streaming chat.** The chat waits for a day; the discount belongs to work nobody waits on.
* **One run per batch for ever.** Simpler for the verifier, but the owner chose larger, mixed batches; a manifest keeps
  every line bound to its run.

## Open questions for the owner

1. Does the production gateway pass through the batch and files endpoints, `background`, `service_tier` and provider
   routing? (*unverified*)
2. ~~May a batch carry several runs' lines?~~ Answered 2026-11-29: yes, signed as a whole through a manifest
   (decision 7, slice D11).
3. Is the `usage/v1` extension allowed to gain optional members for the urgency served and the discount?

## Amended 2026-11-30: slice D1 is built

Slice D1 is in `adam-model`: `Urgency`, `Mechanism`, `Serves`, `UrgencyPolicy` and the pure `resolve`, plus the provided
`ModelClient::serves` (default: `Interactive` only). The rest of the ADR is unchanged and nothing calls `resolve` yet.
The names the ADR left open are now fixed:

| Setting | Values | Default |
|---|---|---|
| `MODEL_URGENCY_CEILING` | `interactive`, `deferred`, `bulk` | `bulk` (no ceiling) |
| `MODEL_URGENCY_FALLBACK` | `nearest`, `fail` | `nearest` |
| `MODEL_URGENCY_RETENTION` | `allow`, `forbid` | `allow` |

Any other word is exit 78. `MODEL_UPSTREAM` and the `urgency` field of a request are not built: they belong to the
slices that read them (D2, D6, D10). A ceiling is a cap, not a lack of support, so `fail` does not refuse a call the
ceiling lowered. `ModelError::Unsupported` (class `Unsupported`) is the refusal, and `Usage` gains an optional
`urgency` note (`asked` beside `served`). The evidence is on the
[agent page](../../.agents/docs/decisions/0098-a-model-call-has-an-urgency-and-each-provider-declares-which-urgencies-it-can-serve.md).

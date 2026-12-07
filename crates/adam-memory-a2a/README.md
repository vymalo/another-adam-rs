# adam-memory-a2a

The delegating promotion pass of adam-rs: `A2aPass` is a [`PromotionPass`](../adam-memory/README.md) whose judge is
another agent that speaks A2A ([ADR 0096](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0096-the-promotion-pass-is-a-port-built-in-by-default-and-a-delegate-over-a2a-can-judge-it.md),
slice P3). It lives here, not in `adam-memory`, so the memory port names no A2A type and no HTTP client.

## What a pass does

1. **Locally**, as the built-in pass does: submit L1's changed problems as evidence and find the candidates with the pure
   rule (`adam_memory::PassLocal`). No candidate, no call: the delegate is not even asked.
2. Read the delegate's agent card (`<url>/.well-known/agent-card.json`). If it does not declare
   `https://agents.vymalo.com/a2a/extensions/promotion/v1`, fail `Unsupported` and send nothing.
3. Send **one task**: a user message with one `DataPart` (`application/vnd.adam.promotion+json`,
   `adam.promotion.request/v1`), the extension in `A2A-Extensions` and in the message, and the message id
   `promo:<pass id>`. Poll `GetTask` (500 ms, growing to 10 s) until the task ends or the deadline passes.
4. Validate the **whole** answer (one artifact, one `DataPart`, `adam.promotion.verdicts/v1`, parsed with
   `deny_unknown_fields`), then record each approval through `Memory::record`.

The request holds: the pass id, the thresholds, and per candidate its promotion id, audience, scrubbed root cause and
remedy, counts, score and the opaque `l1:` labels. It holds **no L1 key, no run, conversation or caller id, no message,
no tool output, no repository, path or host, and no token**; the tests read it off the wire.

## Fail closed

| What happened | Class | Written | Watermark |
|---|---|---|---|
| no URL or token, a URL that is not https (or loopback http), credentials in the URL | `Delegate::new` refuses (`ConfigError`, `Invalid`) | none | none |
| the card cannot be read, the connection fails, the delegate is down | `Transient` | none | unchanged |
| the card lacks `promotion/v1` | `Unsupported` | none | unchanged |
| the token is refused (HTTP 401 or 403 on the card, JSON-RPC `-32000`) | `Unauthenticated` | none | unchanged |
| the task fails or is cancelled | `Transient` | none | unchanged |
| the task is rejected, or asks for input or authorization | `Rejected` (the task is cancelled) | none | unchanged |
| no answer within `Delegate::timeout` (default 10 minutes) | `Transient` (the task is cancelled, best effort) | none | unchanged |
| the answer is not valid: wrong schema or pass id, an id that was not sent, a repeat, an unknown decision or field, a blank or over-long reason, a suggestion on a rejection, not one artifact of one `DataPart` | `Invalid` | none | unchanged |
| L2 is unreachable | the memory error's | none | unchanged |

All of these are `PassError::Adapter { class, .. }` (or `Memory`), and a failed pass answers `Err`, so the caller keeps
its watermark. A candidate the answer omits is `Deferral::NoVerdict`; a delegate's `defer` is `Deferral::Delegate`;
candidates past 64 or 256 KiB of request are left to the next pass (`NoVerdict`).

## The delegate may suggest the lesson's text

An `approve` may carry `remedy` and `rationale`, and echo `root_cause` and `audience`. The suggestion is checked before
any write with the `LessonSettings` the deployment's `Memory` was built with (`adam_memory::prepare`: the scrubber, the
redaction marker, the address check and the size bounds), and it must keep the candidate's root cause and audience. A
suggestion that fails is **that verdict's** rejection with the reason `suggestion_refused`; the other verdicts stand and
the candidate is judged again next pass. The lesson's `provenance.review` is `delegate`, or `delegate:<pass id>` when
the text is the delegate's.

## The token

`Delegate::new(url, SecretString)` is the only way in, so there is no pass without a URL and a token. The token is exposed
once, to the `Authorization: Bearer` interceptor; it is in no `Debug`, error or log line (a test reads the logs of passes
that succeed and fail), and no redirect is followed. Only interfaces of the card on the configured origin are called, so
the token goes only where it was configured.

## Use

```rust,ignore
let delegate = Delegate::new("https://judge.example.com", SecretString::from(token))?
    .timeout(Duration::from_secs(600));
let pass = A2aPass::new(local, memory.clone(), lesson_settings, delegate).scope_label("my-scope");
```

`local` is a `PassLocal`; `lesson_settings` is what `memory` was built with. Both binaries build their pass with `build_pass(settings, PassParts)`, which makes the built-in pass or this one from the
deployment's `PromotionSettings` and runs it as a scheduled run (`adam_service::with_promotion`). `PassParts::evidence` is the
store `MEMORY_URL` names in the binaries (`adam_service::promotion_evidence`), so several processes agree on a candidate; `None`
files the evidence in the process's own memory (one process is one L1 scope; a restart forgets it).

## The sample delegate and one pass (slice P4)

Two examples, whose sources are in `dev/promotion-delegate/`, make the extension runnable:

* `promotion-delegate` is a small A2A server (`adam-a2a`) whose card declares `promotion/v1`
  (`ExtensionConfig::promotion()`) and which judges by a fixed rule, with no model: approve, unless the remedy holds
  `rm -rf`, `--force`, `--no-verify` or `| sh`, then reject. An approval suggests the remedy as a sentence and a rationale
  that counts the evidence, and echoes the root cause and audience. `DELEGATE_LISTEN` (default `127.0.0.1:8095`) and
  `DELEGATE_TOKEN` (default the dummy `dev-token`) configure it.
* `promotion-pass` runs one `A2aPass` over in-process stores (`adam-memory-testkit`) with two candidates against the
  delegate at `DELEGATE_URL`, and prints one `key=value` line per fact.

`dev/promotion-e2e.sh` builds both, runs them and asserts the outcome (a card that declares the extension, one lesson with
the delegate's text, one rejection, a watermark that advanced, and a wrong token that fails and writes nothing). It is not
in CI. `PROMOTION_EXTENSION` is now declared in `adam-a2a` (`wire::PROMOTION_EXTENSION` re-exports it, so no path changed);
this crate depends on `adam-a2a` without its server feature.

## Numbers on the wire

A task's or a message's data crosses A2A as a protobuf `Struct`, whose only number is a double, so a count the pass sends
as `6` can reach a delegate as `6.0`. The counts and thresholds of `wire` (`successes`, `runs`, `min_runs`,
`window_seconds`, ...) read a whole double as that number. A fraction, a negative number, a value that is not finite
or one past 2^53 is refused, never rounded.

## Tests

`tests/conformance.rs` runs `promotion_pass_conformance!` against a fake delegate. `tests/delegate.rs` holds the gates
(`a_verdict_for_an_unsent_id_applies_nothing`, `a_down_delegate_advances_nothing`, `a_request_holds_no_key_or_id`,
`no_log_line_holds_the_token`), each failure row and the suggestion cases. The fake delegate (`tests/support/mod.rs`) is a
real `adam-a2a` server whose backend plays the judge from a `Script`, with modes for bad answers, a slow or endless
task, a failing task and an undeclared extension. It needs no database. `tests/wire_numbers.rs` reads a request whose numbers are all doubles, and refuses the counts that are not
exactly whole.

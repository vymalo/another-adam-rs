# Extensions

What an adam agent's card can list, what is actually served, and where each contract is written. For agents (the test
that proves each row, the code that lists it, and the check that keeps this table whole):
[Extensions: the evidence](../../.agents/docs/reference/extensions.md).

An extension is optional. A client reads the agent's card, activates only the URIs it lists, and a client that does not
know one ignores it, so every extension is removable without breaking plain A2A. How a client activates one, and how the
rest of the server looks from outside: [The A2A server](a2a-server.md). The decision behind the family:
[ADR 0006](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0006-a2ui-and-the-vymalo-extensions-in-adam-rs.md).

## The table

Twenty-three URIs, one row each. **Listed** says when the card carries the URI, for the coder (`adam-coder`) and for a
folder agent (`adam-agent`). **Served** says whether anything in adam acts on it once a client activates it. **Contract**
is the page on [the system's site](https://vymalo.github.io/another-agentic-system/api/extensions), where the
orchestration layer writes what a client sends and reads. The pages exist on its `main` (*verified* 2026-11-26, the
files of its `docs/api`).

| Extension | URI | Listed on the coder's card | Listed on a folder agent's card | Served | Contract |
|---|---|---|---|---|---|
| A2UI v1.0 | `https://a2ui.org/a2a-extension/a2ui/v1.0` | always | always | yes: surfaces are drawn, and the renderer's offer is read on every turn | A2UI's own specification (not ours); the card entry is in [`ui-catalog-v2`](https://vymalo.github.io/another-agentic-system/api/ui-catalog-v2) |
| UI catalog v2 | `https://agents.vymalo.com/a2a/extensions/ui-catalog/v2` | always | always | yes | [`ui-catalog-v2`](https://vymalo.github.io/another-agentic-system/api/ui-catalog-v2) |
| Thread tools | `https://agents.vymalo.com/a2a/extensions/thread-tools/v1` | always | always | yes, and the contract's `request_upload` tool is called by the coder's `share_file` (see `uploads/v1`). A folder agent that starts lean (`tools_loading` `lazy` or `searchable`) offers a relayed tool only after `load__group__mine` loads it, unless the listing says `_meta["thread-tools/v1"].loading` is `"eager"` (ADR 0066, S2); the contract's own tools are always offered | [`thread-tools-v1`](https://vymalo.github.io/another-agentic-system/api/thread-tools-v1) |
| Mentions | `https://agents.vymalo.com/a2a/extensions/mentions/v1` | always | always | yes: the mentioned agents are the run's context, and `ask_agent` asks them | [`mentions-v1`](https://vymalo.github.io/another-agentic-system/api/mentions-v1) |
| Questions | `https://agents.vymalo.com/a2a/extensions/questions/v1` | always | always | yes: the `questions` tool asks a set of up to 8 questions (a data part of `application/vnd.vymalo.questions+json` beside the lines of text), reads the answer (`application/vnd.vymalo.questions-answer+json`), checks it with `adam-questions` and gives the model a summary; no `params` (version 1 fixes the limits); an option's `explore` is not served: it is dropped, as the contract says for a card with no `child-sessions/v1` helper | [`questions-v1`](https://github.com/vymalo/another-agentic-system/blob/main/docs/api/questions-v1.md) |
| Steer | `https://agents.vymalo.com/a2a/extensions/steer/v1` | always | always | yes | [`steer-v1`](https://vymalo.github.io/another-agentic-system/api/steer-v1) |
| Steps | `https://agents.vymalo.com/a2a/extensions/steps/v1` | always | always | yes | [`steps-v1`](https://vymalo.github.io/another-agentic-system/api/steps-v1) |
| Text stream | `https://agents.vymalo.com/a2a/extensions/text-stream/v1` | always | always | yes, the reply and the model's reasoning | [`text-stream-v1`](https://vymalo.github.io/another-agentic-system/api/text-stream-v1) |
| Usage | `https://agents.vymalo.com/a2a/extensions/usage/v1` | always | always | yes: a report per model call (with an optional `urgency` member `{asked, mechanism, note?: {served, cause}}` for a call that asked for more than the stream, ADR 0098; and an optional `billingId`, the model gateway's debit id for the call, left out when the gateway sent none; and an optional `responseId`, the provider's id of the model response, left out when the call's wire stores none), and the totals on the task | [`usage-v1`](https://vymalo.github.io/another-agentic-system/api/usage-v1) |
| Build | `https://agents.vymalo.com/a2a/extensions/build/v1` | always | always | yes: information only, there is nothing to activate | no contract page yet; adam's side is [ADR 0028](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0028-the-card-says-which-build-answers.md) |
| Access tier | `https://agents.vymalo.com/a2a/extensions/access-tier/v1` | always, the tiers up to `MAX_ACCESS_TIER` | always, the same | yes: the coder's own tools by name, a folder agent's by [what its name says](../../bin/adam-agent/README.md#profiles); `adam-engine` reads `Say::with_tier` | [`access-tier-v1`](https://vymalo.github.io/another-agentic-system/api/access-tier-v1) |
| Modes | `https://agents.vymalo.com/a2a/extensions/agent-mode/v1` | when the agent has any mode: a file in `modes/` | the same | yes: a message names the mode its run works in, and the mode narrows its tools | no contract page yet (ANR-979); adam's side is [ADR 0039](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0039-the-agent-loop-takes-opencodes-structure-and-agents-get-plugins.md) |
| Commands | `https://agents.vymalo.com/a2a/extensions/commands/v1` | when the agent has any command: a file in `commands/`, or a prompt of one of its MCP servers | the same | yes | [`commands-v1`](https://vymalo.github.io/another-agentic-system/api/commands-v1) |
| Child sessions | `https://agents.vymalo.com/a2a/extensions/child-sessions/v1` | when the root agent has a subagent, local or remote | the same | yes | [`child-sessions-v1`](https://vymalo.github.io/another-agentic-system/api/child-sessions-v1) |
| Schedules | `https://agents.vymalo.com/a2a/extensions/schedules/v1` | only when the deployment sets `A2A_SCHEDULES=true` (off by default); `params` are `kinds` (`cron`, `at`, `after`), `maxPerCaller`, `minIntervalSecs`, `maxPromptBytes` | the same | yes: a message that activates it carries `metadata[URI] = {"op": "create" \| "list" \| "delete", ...}` and starts no run; the answer is a `completed` task whose `schedules` artifact holds the result. `create` takes one of `cron`, `at`, `after`, an optional `timezone` and a `prompt`; `delete` takes `id`. A schedule is the authenticated caller's: another caller sees and deletes nothing of it, and the anonymous caller may make none. Each firing is an ordinary task of that caller in the context `schedule/<id>@<due>` (`ListTasks`, `GetTask`). Refused: `invalid params` for a bad timetable, zone, past `at`, too-short interval, empty or long prompt, or another caller's id; `unsupported operation` at the cap; any call while the setting is off | no contract page: this repository's own (agent side: [`docs/reference/a2a-server.md`](a2a-server.md)) |
| Locale | `https://agents.vymalo.com/a2a/extensions/locale/v1` | when `DEFAULT_LOCALE` is set | the same | yes | [`locale-v1`](https://vymalo.github.io/another-agentic-system/api/locale-v1) |
| Identity | `https://agents.vymalo.com/a2a/extensions/identity/v1` | when `PERSON_MODE` is `optional` or `required` (off by default); `params` are `claims` and, when required, `required: true` | the same | yes: the person's assertion is checked and its facts kept. The check of access to a repository is not built | [`person-v1`](https://vymalo.github.io/another-agentic-system/api/person-v1); [ADR 0072](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0072-the-coder-verifies-who-the-person-is-and-asks-github-before-it-touches-a-repository.md) |
| Reasoning | `https://agents.vymalo.com/a2a/extensions/reasoning/v1` | when the deployment profiles the model (`MODEL_ALIASES_FILE`) and the model takes a level, or when a model the card offers (`model-pick/v1`) takes one (then `efforts` is `[]` and a message that picks that model names a level among its own) | the same | yes: a named level reaches every model call; the echo of the effort on the task is not built yet | no page of its own; the system describes how it reads it in [`model-pick-v1`](https://vymalo.github.io/another-agentic-system/api/model-pick-v1), and adam's side is [ADR 0063](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0063-a-reasoning-effort-is-one-setting.md) |
| Model pick | `https://agents.vymalo.com/a2a/extensions/model-pick/v1` | when the deployment offers a model besides the agent's own; the card also names the agent's own model (`params.defaultModel`) and each model's reasoning levels (`efforts`, `defaultEfforts`) when its profile lists them | the same | yes: a pick, and an effort read against the picked model's levels | [`model-pick-v1`](https://vymalo.github.io/another-agentic-system/api/model-pick-v1) |
| Prompt statement | `https://agents.vymalo.com/a2a/extensions/prompt-statement/v1` | with `MODEL_AUTH=injector` | the same | yes, on adam's side: the person's pair goes on every model call (entry below) | no contract page yet; adam's side is [ADR 0077](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0077-a-model-call-carries-the-prompt-statement-and-the-persons-envelope.md), amended by the owner's decision of 2026-12-03 |
| File references | `https://agents.vymalo.com/a2a/extensions/file-refs/v1` | when the model wire is `responses` (the default) | never needed: it needs no activation | yes: a data part of `application/vnd.vymalo.file-ref+json` becomes a file part of the message; a malformed one refuses it. The card also lists the file types in `defaultInputModes` | [`file-refs-v1`](https://vymalo.github.io/another-agentic-system/api/file-refs-v1) |
| Uploads | `https://agents.vymalo.com/a2a/extensions/uploads/v1` | always | always | yes: the coder's `share_file`, a folder agent's `share_text` (opt-in in `tools:`) and the files of a `files: true` MCP result go by reference over the inline threshold | [`uploads-v1`](https://vymalo.github.io/another-agentic-system/api/uploads-v1) |
| Promotion | `https://agents.vymalo.com/a2a/extensions/promotion/v1` | never: it is the **delegate's** to declare, a judge of the promotion pass | never | yes, on the client side: `A2aPass` (`adam-memory-a2a`) reads the delegate's card and sends nothing without it; the sample delegate in `dev/promotion-delegate` declares it and answers (`dev/promotion-e2e.sh` runs one pass against it); no shipped agent serves it | no contract page yet; adam's side is [ADR 0096](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0096-the-promotion-pass-is-a-port-built-in-by-default-and-a-delegate-over-a2a-can-judge-it.md) |
| Revision activity | `https://agents.vymalo.com/a2a/extensions/revision-activity/v1` | never: an HTTP route, not a card entry | never | yes: `GET /internal/activity/revision` on the activity route's listener, same bearer; epochs and the open runs this build can step, counts only | no contract page; see [ADR 0083](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0083-the-activity-route-has-a-listener-and-tokens-of-its-own.md) |

## The questions entry

The `questions/v1` entry has no `params`: version 1 fixes the limits (1 to 8 questions, 2 to 20 options, a set of at
most 64 KiB, an answer of at most 16 KiB). An agent asks with its tool `questions { title?, intro?, questions[] }`; the
tool adds `v` and `askId` and checks the set with the crate `adam-questions`, and **refuses an invalid set to the
model with the error's code**. A valid set parks the run, and its status message holds two parts, in this order: the
questions as numbered lines of text, and a data part of media type `application/vnd.vymalo.questions+json` with the
set. The answer is a data part of media type `application/vnd.vymalo.questions-answer+json` (with the files it names
as `file-refs/v1` parts): it is checked against the set, a broken one is asked again with its code, and a good one
reaches the model as a short summary. "Not now" (`skipped: true`) ends the call and the run goes on. Words typed
instead of using the set reach the model as they are, and no words are a consent to a repository or a merge. `ask_user`,
its `Choices` form and its re-asks are gone; no agent keeps them. An option's `explore` is dropped for now: the agent
offers no `child-sessions/v1` helper for it, which the contract says to treat that way.

## The identity entry

`identity/v1` tells the agent who a message was sent for: a short-lived assertion the orchestrator signs, with a pseudonym and no e-mail address. The agent checks it before anything is written, and refuses a bad one in every mode. Keys that cannot be had are a retryable error: the agent never serves a message it could not check. The run keeps the facts in the protected context key `vymalo.verifiedPerson`, never the assertion. [The settings](environment/04-a2a-features-signing-traces-and-notifications.md#who-the-person-is-identityv1-roles-that-serve-a2a), [the checks](../../crates/adam-person/README.md).

## The prompt-statement entry

A client that activated `prompt-statement/v1` puts one entry in a message's metadata under the URI:

```json
{"user": "<the person's COSE envelope, base64url>", "binding": "<base64url CBOR preimage of the envelope's payload>"}
```

Both members are required, and no other member is allowed. `user` is at most 1,024 base64url characters and `binding` at most 1,368 (1 KiB decoded). The
agent checks shape and size only; the gateway in front of the model recomputes the payload from the binding and
verifies the envelope.

* **Every model call of the run carries the pair**, byte for byte, as `Prompt-User-Signature` and `Prompt-Binding`,
  beside `X-Run-Id`. adam sends no `Prompt-Statement` and signs nothing. A newer message's pair (a steer or a new
  message of the task) replaces the old one; a message with no entry keeps the one the run has.
* **The old shape is refused.** An entry with a `statement` member, a missing member or a malformed value refuses the
  message (the error names the member, never its value). This is a hard cutover, not a mode. A run whose stored
  state holds the old shape loads with no pair, so its next call is refused by the gateway and the run parks (below).
* **Gateway refusals.** `prompt_expired` parks the run until the person's next signed message (`Park::UntilWoken`).
  `prompt_signature_invalid` and `prompt_signature_required` do not park it: the call fails.

## What to read from it

* **A listed URI is a promise the agents keep, for every file they can send.** `uploads/v1` is on every card. A file over
  the inline threshold (the folder's `limits.max_inline_upload_bytes`, else `UPLOADS_INLINE_MAX_BYTES`, else 10 MiB) goes
  to the bucket by reference when a message of the conversation activated the extension and the run holds a thread-tools
  grant; otherwise it is refused, never inlined. It is served by the coder's `share_file`, by a folder agent's
  `share_text` (a text file the agent writes or a long result it kept; **opt-in**: name it in the folder's `tools:`) and
  by a file of an MCP result with `files: true` (inline stays 4 MiB where the run cannot upload; a threshold under 4 MiB
  refuses a larger file instead). Closes the agents' side of
  [vymalo/another-adam-rs#282](https://github.com/vymalo/another-adam-rs/issues/282) and row 10 of
  [Parity](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/parity.md). The orchestration layer's side is built; the end-to-end through it is not (it is proven here on a
  fake thread-tools endpoint and a mock bucket).
* **A conditional row is listed exactly when it is served.** The process adds the entry when its own configuration makes
  it true (a locale, a profiled model, a subagent, a signed model call), and a card that already lists the URI keeps its
  own entry. A deployment that sets none of them lists none of them.
* **The folder agent and the coder both list `access-tier/v1`** (`MAX_ACCESS_TIER`, default `auto`). The coder's tools are classified one by one; a folder agent's by name (the file tools that write need `edits`, a server's tool is `plan` only when its name starts with a reading word, anything unknown needs `auto`), so with the default cap a message that names no tier changes nothing.
* **Three URIs have no contract page on the system's site yet**: `build/v1`, `prompt-statement/v1` and `agent-mode/v1`. Their contracts are
  adam's own ADRs, linked in the table. The system's index of extensions says the orchestrator reads `build/v1` and does
  not yet send `prompt-statement/v1` (its own words on 2026-11-26, *unverified* here: that is its code, not ours; the
  entry above is the shape adam now reads); the
  modes page and the composer's switch are ANR-979.
* **A model pick can ask a question.** Picking another model mid-run (or a deployment that changed gateway or wire under a run) makes the run say what the switch costs, as a step, and, by default (`MODEL_SWITCH_CONFIRM=on`, [environment](environment.md)), wait in `input-required` for a yes before it calls the new model. No new extension: it is the ordinary question and the `steps/v1` step ([ADR 0097](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0097-adam-speaks-three-model-wires-responses-by-default-and-a-switch-says-what-it-costs.md)).
* **Reasoning has no page of its own** on either side: adam's ADR 0063 is its contract and the system's `model-pick-v1`
  says how a client uses it beside the model pick.
* **A third-party fact**: A2UI v1.0 is the A2UI project's specification, not an adam contract. What adam lists and reads
  is described in [ADR 0056](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0056-a2ui-v1-0-only-a-hard-cutover.md); the specification itself is *unverified*
  here.

## This table is held whole

A check in `tools/docs-check` reads every extension URI the card builder defines in
`crates/adam-a2a/src/extensions.rs` and fails when this page lacks one, naming the URI. Adding an extension to the card
means adding its row here in the same change. How the check works:
[the evidence page](../../.agents/docs/reference/extensions.md#the-check).

# Mixed batches: what a verifier checks

For the gateway in front of the model. [`adam-model-responses`](../../crates/adam-model-responses/README.md) can put the
`Bulk` calls of several runs in one OpenAI batch (ADR 0098, slice D11), **off unless a deployment turns it on**. This page
is the contract the gateway implements to accept such a batch. The agent's side, with the code and the tests, is
[the agent page](../../.agents/docs/reference/mixed-batches.md).

A gateway in front of the model that implements this contract checks the three requests of a mixed batch. Everything
else (poll, download, cancel) is sent per run like any call. *None of it is verified against a provider*: that
OpenAI ignores the extra part is *unverified* (2026-12-03), so the gateway **must** remove `adam_manifest` before it
forwards the upload.

## How the client behaves

Each run still gets its own job id, `batch:<batch id>#<base64url of the run's job key>`. A run polls and cancels with
its own signature and reads only the line of its key (`custom_id`) from the output or the error file. A one-run
batch's id has no `#`, and both kinds poll the same way.

**Who is mixed.** A call is mixed only when the run's credentials carry the person's pair for it: it names a run, and the provider
([`InjectedRun`](../../crates/adam-model/README.md)) gives a `Prompt-User-Signature` and a `Prompt-Binding`. A call
that names no run, or whose credentials carry no pair, takes the **one-run path**, where the gateway refuses it. The
one-run path meets the same credentials, so a refusal comes back as that call's error: **a call is never dropped and
never sent under another run's name.**

**Cancel.** One run's `cancel` does not touch the others: the run abandons its line and ignores the result. The
provider's batch is cancelled only when this process knows every line of the batch is cancelled. A process that did
not make the batch (a restart) cannot know its other lines, so it **never** cancels a mixed batch: the cost is a
batch that runs although every run gave up, never a lost answer.

## The upload

**1. `POST {base}/files`**, `multipart/form-data`, parts in this order, boundary as the `Content-Type` says:

| Part | Content |
|---|---|
| `purpose` | `batch` |
| `adam_manifest` | the manifest `M`, UTF-8 JSON (`application/json`), below |
| `file` | the JSONL file `J` (`application/jsonl`) |

Headers: `X-Run-Id: U`, `Prompt-User-Signature` and `Prompt-Binding`, as on any call. **The batch-level proof is
that pair**: the person's envelope and the preimage of its payload (the owner's decision of 2026-12-03). The pair
covers no body: it names the person's message, not the bytes. `U` is the run of the first line. The gateway requires
`U` to be one of `M`'s runs.

**2. The manifest `M`** (compact JSON; its hash is over its exact bytes, no canonical form is needed):

```json
{
  "version": 1,
  "endpoint": "/v1/responses",
  "created": 1796000000,
  "window_secs": 10,
  "jsonl_sha256": "<hex SHA-256 of J>",
  "lines": [
    {
      "custom_id": "run-a/model:1",
      "run": "run-a",
      "body_sha256": "<hex SHA-256 of this line's body bytes>",
      "proof": {
        "prompt_user_signature": "<run-a's Prompt-User-Signature for this line>",
        "prompt_binding": "<run-a's Prompt-Binding for this line>"
      }
    }
  ]
}
```

`lines[i]` is line `i` of `J`. `custom_id` is the run's job key and is unique in the file.

**3. The file `J`.** One line per entry, each exactly `{"custom_id":C,"method":"POST","url":E,"body":B}` and `\n`,
where `C` and `E` are JSON strings, `E` is `M.endpoint`, and **`B` is the line's body bytes**: the bytes between the
first `,"body":` of the line and its final `}`. `B` is compact JSON with no raw newline, so the file splits on `\n`.

**What the gateway checks, in this order, and one failure refuses the whole upload (no part is forwarded, nothing is
stored):**

1. The pair of the request passes the gateway's checks of a direct call (present once each, the binding hashes to the
   envelope's payload, the envelope is fresh and verifies), and `U` is in `M.lines[*].run`.
2. `M` parses with `version` 1, and `SHA-256(J)` is `jsonl_sha256`.
3. `J` ends with `\n`, has `len(M.lines)` lines, and line `i` is the shape above for `M.lines[i]`: `custom_id` equals
   the entry's, `method` is `POST`, `url` is `M.endpoint`, exactly those four members, `B` is valid JSON equal to
   the line's `body`. `custom_id`s are distinct. (`verify_upload` does 2 and 3.)
4. **`SHA-256(B)` equals `M.lines[i].body_sha256`.** A line whose body does not match its hash refuses the upload.
5. For every `i`: `proof.prompt_user_signature` and `proof.prompt_binding` pass the checks of the headers of a direct
   call of run `M.lines[i].run`. The run's person is the one the envelope names; **a pair that fails refuses the
   upload.** An envelope is reusable by design, so there is no nonce to spend; its age is checked as for a direct call.

On success the gateway stores, under the file id the provider answers: the SHA-256 of `M`, the set of
`(custom_id, run)` and the person of each run, and forwards `J` with `purpose=batch`.

**`POST {base}/batches`**, sent for `U`: `input_file_id` must be a stored, verified file; `metadata.adam_manifest_sha256`
must equal the stored SHA-256 of `M` (it is `sha256_hex(M)`); `completion_window` `24h`, `endpoint` `M.endpoint`. The
batch id is bound to the file's runs.

**Poll, download, cancel** (`GET /batches/{id}`, `GET /files/{id}/content`, `POST /batches/{id}/cancel`) are sent for
the calling run `R`: allowed only when `R` is one of the batch's runs. **The gateway must filter the output and the
error files to the lines whose `custom_id` belongs to `R`**: the file holds every run's answer, and `R` must not read
another's (this crate reads its own line by `custom_id`, so a filtered file works). A `POST /batches/{id}/cancel` reaches the gateway only when every line of the batch is cancelled (see *Cancel*), so it
is allowed to any run of the batch.

## Not protected

A manifest binds *lines to runs*, not *runs to each other*: runs of different persons or tenants
can share one batch, and the provider sees them together. Mix only runs that may share a provider job.

# Mixed batches: rules to check

For people: [Mixed batches: what a verifier checks](../../../docs/reference/mixed-batches.md), the contract a gateway
implements. This page is what to check when you change the collector, the manifest or the signature inputs.

## Invariants

* **A call is never dropped.** A run with no pair, or with no run, takes the one-run
  path (`mixable` returns `None`, `crates/adam-model-responses/src/batch.rs`); a refusal comes back as that call's error.
* **Signed bytes are sent bytes.** The line is built by hand (`mixed::line_bytes`), the body hash is taken over the same
  `Vec<u8>` that is written, and `assemble` runs `verify_upload` on the file and the manifest **before** anything is sent.
  A change to the line shape changes the contract: bump `MANIFEST_VERSION` and the page for people.
* **A proof is the run's own pair**, got from `HttpEndpoint::signature_headers_at` with the endpoint as the target:
  adam signs nothing. Only `Prompt-User-Signature` and `Prompt-Binding` are carried; a token never is.
  A run with a pledge is not mixed (`crates/adam-model-responses/tests/mixed.rs`
  `a_run_the_projects_owner_pays_for_is_not_mixed`).
* **The upload carries the first line's run's pair.**
* **Cancel is per line.** `Collector::cancel_line` says `Batch` only when this process holds every line of the batch
  and all are cancelled; anything else abandons. A restart never cancels a mixed batch.
* **Job id** `batch:<id>#<base64url key>`: `batch_id` strips the suffix, `line_of` reads it; a bad suffix is `NotFound`.
* Shared state is `adam_cell::Cell` and `tokio::sync` only (rule 11); no `Cell` is held across an `await`.

## Evidence

| Gate (ADR 0098 D11) | Test |
|---|---|
| a line whose body does not match its hash refuses the whole upload | `mixed::tests::a_changed_line_refuses_the_whole_upload`, `a_body_that_no_longer_hashes_refuses_assembly`, `a_refused_upload_sends_nothing_and_tells_every_run` |
| a run the credentials refuse is not in the batch | `tests/mixed.rs` `a_run_the_signer_refuses_is_not_put_in_the_batch` |
| a run with no pair is not mixed | `tests/mixed.rs` `a_run_with_no_signer_is_not_mixed` |
| each run journals its own job id, found again after a restart | `tests/mixed.rs` `two_runs_share_one_upload_and_each_gets_its_own_answer` |
| one run's cancel leaves the others' answer intact | `tests/mixed.rs` `one_runs_cancel_leaves_the_others_answer_intact` |
| the job suite with mixing on | `tests/batch_conformance.rs`, module `mixed` |

## Known limits

* Whether OpenAI ignores the extra `adam_manifest` part is *unverified*: the gateway strips it.
* An upload the gateway refuses fails the whole batch for every run.
* The output file holds every run's answer: the gateway filters it per run.
* Runs of different persons can share a batch; adam does not group by person.

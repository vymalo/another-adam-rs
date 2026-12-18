# Features and environment

`aws-lc` (default): the TLS provider reqwest and rustls link; a host that installs its own builds
with `default-features = false`. The crate reads no environment variable.

## Tests

* **Unusable model output.** An answer that says the tool-call arguments are not valid JSON (llama.cpp's "Failed to parse tool call arguments as JSON", or the gateway's code `model_output_invalid`) is `ModelError::OutputInvalid`, class `Rejected`: the run does not send the same request again, and the error keeps none of the upstream text. Any other upstream message in an error is cut to 160 characters (`errors::MAX_DETAIL`); a run records at most 300 characters of an error (`adam_runtime::MAX_ERROR_CHARS`), and keeps an agent's own failure, such as the coder's failing checks with their findings, whole up to 32,768 characters (`adam_runtime::MAX_VERDICT_CHARS`).
* `tests/refusal_forms.rs`: each form of a refusal (the stream's `Error-Code` header, the signed wire's `details.error_code`) parks the run as the old problem type did, with the status and `Retry-After` unchanged; `errors.rs` unit tests read both forms and the old JSON ones.

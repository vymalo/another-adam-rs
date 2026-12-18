# Where it sits

An **adapter** of the model port in [`adam-model`](../../adam-model/README.md).
It speaks `POST {base_url}/chat/completions`, so it works with any server or
gateway that mirrors that protocol. Agents hold an `adam_model::DynModel` and
never see this crate's types. Retries are not done here: failures map onto
`ModelError` and the runtime decides.

It is the **chat wire** of ADR 0097:
the request body and the reading of chat chunks live here (`src/wire.rs`), and everything the
wires share (the HTTP client, the credentials asked for each call, the `401` retry, the refusal and
status mapping, the SSE framing and its caps, the CA roots, the endpoint id) lives in
[`adam-model-http`](../../adam-model-http/README.md) (slice W0, no behaviour change). The public
names below are unchanged: `ExtraRoots`, `MAX_CA_FILE_BYTES` and `endpoint_for_logs` are
re-exported, and `OpenAiConfigError` is now an alias of `adam_model_http::HttpConfigError` (same
variants, same classes). The suite every wire passes, `model_client_conformance!`, runs over this
client in `tests/conformance.rs` ([`adam-model-testkit`](../../adam-model-testkit/README.md)).

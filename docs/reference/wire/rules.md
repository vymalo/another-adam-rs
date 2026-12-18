# Two kinds of caller, words and rules

- A **third-party caller** speaks standard A2A 1.0: JSON-RPC at `POST /` or HTTP+JSON, SSE streams, a bearer. It reads the
  card, key set, OpenAPI document and API catalogue as JSON. Nothing here changes it.
- A **first-party caller** is built by the same project (the orchestration layer, another adam agent, the platform's
  services). It calls `POST /rpc/procedure.<name>` on the compact signed wire, **never sends a JSON request body**, and
  reads CBOR.

The words (compact signed wire, inner type, answer form, ...): [words](words.md).

## The rules

1. **Both forms exist in every binary.** A deployment lists the ones it serves in `A2A_BINDINGS`; one serving third-party
   callers lists `standard` too.
2. **A first-party caller sends no JSON.** It signs with its leaf. A request with no body carries `Request-Signature`.
3. **Bytes are bytes.** On the signed binding a file part's content is a CBOR byte string, never base64.
4. **`Accept` chooses the answer.** First-party: the answer form (CBOR or a CBOR sequence). Third-party: JSON and SSE.
5. **A refusal follows the caller.** A refused signed call is CBOR; a third-party caller keeps its binding's JSON envelope.
6. **Files out are references.** A file over the inline threshold leaves by `uploads/v1`; a first-party caller asks for a
   presigned URL for the bytes.
7. **Discovery stays JSON** for every caller: card, key set, OpenAPI, catalogue.

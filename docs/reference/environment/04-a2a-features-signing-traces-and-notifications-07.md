# Optional a2a features, signing, traces and notifications (7)

**`MODEL_AUTH=leaf`.** Each model call is signed in process with the current leaf, on the compact signed wire of
`adam-cose-stream` (`application/vnd.another.cose+cbor-seq; v=1`). The claims name the method, the request's path
(without the query) and the body's content type (`application/json`); `exp` is 60 s from the signature and never past
the leaf's end. A body of at most 4,096 bytes is one signed message. A larger body is a signed stream of 16 KiB
chunks, and the request carries `Stream-Header`, the base64url of the head. A call is signed again at each attempt,
with a new nonce. No key and no bearer is sent. `X-Run-Id`, `Prompt-User-Signature` and `Prompt-Binding` are sent
unchanged beside the signature. With no valid leaf the call fails with a transient error and nothing is sent. The
gateway's refusals park the run as they do for the injector (`missing_identity` and `signature_refused` on a timer,
`prompt_expired` until the person's next message).

### The person's signature

The person's device signs each prompt; the agent passes that signature to the model gateway on every model call of the
run, byte for byte, as two headers beside `X-Run-Id`:

| Header | Content |
|---|---|
| `Prompt-User-Signature` | the person's COSE envelope, base64url, from the `user` member of the `prompt-statement/v1` entry of the message (at most 1,024 characters) |

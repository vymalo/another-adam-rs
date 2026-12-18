# Where it sits (2)

`schema/a2a.cstack` is the A2A methods as CrateStack procedures. With the feature `server` the router also serves
`POST /rpc/procedure.<name>` (`rpc::server`), over the same handler as JSON-RPC and HTTP+JSON, so a call gives the same result on all of
them (`tests/rpc_conformance.rs`). With the feature `client`, `rpc::client` is the generated client, `signed::SigningTransport` signs each call
with the caller's own leaf on the compact signed wire (a single message up to 4 KiB, a stream above) and reads the answer form, and
`rpc::convert` turns `a2a-lf` values into the schema's and back. Every input starts with `caller`, `thread`, `iat`, `envelope` and
`extensions`; the reference is in [the A2A server page](../../../docs/reference/a2a-server.md#the-procedures-on-rpc).

`/rpc` takes the compact signed wire only. `ServerOptions::with_signed_rpc` mounts it with an `IdentityPolicy`: a `CallVerifier` (the port; `RequestVerifier` is the implementation over `adam-request-verify`) opens and checks the signed body before the router sees it, and `identity.mode` (`IdentityMode::Stamp` or `Envelope`, ADR 0110) says whose call it is. Without it there is no `/rpc`, and the bearer token is not read there.

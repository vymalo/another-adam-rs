# The `/rpc` procedures and the API catalogue

## `/rpc` (ADR 0108)

`schema/a2a.cstack` declares the A2A methods as CrateStack procedures. With `server` the router
serves `POST /rpc/procedure.<name>` over the same handler as the other bindings, so all give one
result (`tests/rpc_conformance.rs`). Every input starts with `caller`, `thread`, `iat`, `envelope`
and `extensions` ([reference](../../../docs/reference/a2a-server.md#the-procedures-on-rpc)).

`/rpc` takes the compact signed wire only. `ServerOptions::with_signed_rpc` mounts it with an
`IdentityPolicy`: a `CallVerifier` opens and checks the signed body before the router sees it, and
`identity.mode` (`Stamp` or `Envelope`, ADR 0110) says whose call it is. Without it there is no
`/rpc`, and the bearer token is not read there.

With `client`, `signed::SigningTransport` signs each call with the caller's leaf (one message up
to 4 KiB, a stream above), and `rpc::convert` maps `a2a-lf` values to the schema's.

## The catalogue (ADR 0103)

`GET` and `HEAD /.well-known/api-catalog` ([reference](../../../docs/reference/api-catalog.md)).
`Catalog::from_section` checks a `CatalogSection` against the host's `CatalogDefaults` and
writes the answer once. `ServerOptions::with_catalog` mounts it: public for every method, `405`
for the rest. A refusal is a `CatalogError` of class `invalid` that names the key, never the value.

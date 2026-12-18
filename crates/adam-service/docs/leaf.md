# adam-service: the process's own leaf (ADR 0109)

| Item | What |
|---|---|
| `LeafConfig` | `LEAF_SOURCE` (`none`, default; `issuer`; `files`) and its settings, parsed by `ServiceConfig` for every profile and role |
| `LeafSource` | the port, from `adam-leaf` in the public stream repository. `issuer` (`leaf/v1`) and `files` are its adapters; a host binary may give its own |
| `Signing` | an `Arc<LeafHolder>`. `Signing::start(&LeafConfig)` spawns the renewal, `signer()` hands out a `CallSigner`, `ready()` is the readiness check |
| `LeafSigned` | the `ModelCredentials` of `MODEL_AUTH=leaf`. It signs each call's body: a message up to `MESSAGE_MAX` (4,096 bytes), else a stream of `STREAM_CHUNK` chunks with a `Stream-Header`, valid for `CALL_TTL` (60 s). It never sends an unsigned call |
| `leaf::readiness` | `GET /readyz`: 503 without a valid leaf, 200 with one. `Agents::signing` mounts it beside `/healthz` |
| `harden::forbid_dumps` | the process is made non-dumpable first thing in `main` (`adam_leaf::forbid_memory_dumps`). `Dumps::log` says the result once the logger is up |

A binary starts `Signing` once and gives it to the model client (`ModelConfig::with_signing`) and to
`Agents::signing`, so both follow one holder. `ModelConfig::client` for `MODEL_AUTH=leaf` without it is
`HttpConfigError::NoLeaf`. The `CallVerifier` of an incoming call comes with `/rpc` and is not here. Tests:
`tests/leaf_signing.rs`.

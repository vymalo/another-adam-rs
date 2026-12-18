# Features (2)

| Item | What it is |
|---|---|
| `LeafConfig` | `LEAF_SOURCE` (`none`, the default; `issuer`; `files`) and its settings, parsed by `ServiceConfig` for every profile and role |
| `LeafSource` | the port, from `adam-leaf` in the public stream repository: `issuer` (`leaf/v1`) and `files` are its adapters; a host binary may give its own |
| `Signing` | an `Arc<LeafHolder>`: `Signing::start(&LeafConfig)` spawns the renewal, `signer()` hands out a `CallSigner`, `ready()` is the readiness check |
| `LeafSigned` | the `ModelCredentials` of `MODEL_AUTH=leaf`: it signs the body of each call, a message up to `MESSAGE_MAX` (4,096 bytes), else a stream of `STREAM_CHUNK` chunks with a `Stream-Header`, valid for `CALL_TTL` (60 s); it never sends an unsigned call |
| `leaf::readiness` | `GET /readyz`: 503 without a valid leaf, 200 with one; `Agents::signing` makes `serve` mount it beside `/healthz` |
| `harden::forbid_dumps` | the process is made non-dumpable first thing in `main` (`adam_leaf::forbid_memory_dumps`); `Dumps::log` says the result once the logger is up |

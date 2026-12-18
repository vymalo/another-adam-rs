# Features

| Feature | What it compiles in |
|---|---|
| `server` | the router, the agent card, the bearer check, push, the catalogue (the base of both below) |
| `signed` | the agent's own API on `/rpc`, on the compact signed wire: the check of a signed call, the identity rule, the generated server (`cratestack`, `adam-request-verify`, `adam-cose-stream`) |
| `standard` | the standard A2A bindings (JSON-RPC at `/`, HTTP+JSON) and the Swagger UI that documents them |
| `client` | the generated client of `/rpc`, the signing transport and `compact::CompactTransport`, the SDK client's `Transport` over it (a remote subagent or a delegate swaps its transport and keeps the rest) |

The default has `server`, `signed` and `standard`, so one binary holds both bindings and the configuration picks (`A2A_BINDINGS` in `adam-service`: either, both or none).
The card lists exactly the interfaces the build and the options serve. A binding asked for and not compiled in is not served, and the server says so.

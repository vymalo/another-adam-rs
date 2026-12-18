# Where it is served

| Item | Value |
|---|---|
| Binaries | `adam-agent`, `adam-coder`, on the control plane's A2A listener. A worker with no A2A front serves none |
| Authentication | the layer lets the path through for every method; the route answers `405` to what it does not serve. Everything else on the listener still needs a token |
| Code | `adam-a2a` (`catalog`, `ServerOptions::with_catalog`) writes the document and mounts the route. `adam-service` reads `a2a.catalog` and derives the default from the card |
| Tests | `crates/adam-a2a/tests/catalog.rs`: document, headers, `HEAD`, `304`, `405`, each refusal, no credential needed beside a closed A2A endpoint |

The default lists the A2A endpoint with `service-desc` the agent card and `status` `/healthz`. While the docs are on
(`A2A_DOCS`, which needs `A2A_STANDARD`), it adds `service-doc` Swagger UI and `service-meta` the OpenAPI document.

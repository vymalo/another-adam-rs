# adam-model-http

What the model wires of adam-rs share: the HTTP client of one endpoint, the credentials asked for
each call, the status-to-error mapping and the SSE framing. A wire crate owns its request body and
its events; it owns no HTTP.

## Parts

- [Where it sits, API at a glance](docs/where-it-sits.md), [more](docs/where-it-sits-2.md), [more](docs/where-it-sits-3.md), [more](docs/where-it-sits-4.md), [more](docs/where-it-sits-5.md), [more](docs/where-it-sits-6.md)
- [The credential header is the provider's](docs/the-credential-header-is-the-providers.md)
- [Features and environment, Tests](docs/features-and-environment.md)
- [See also](docs/see-also.md)

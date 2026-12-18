# API catalogue reference

The A2A server serves a public API catalogue at `/.well-known/api-catalog` ([RFC 9727](https://www.rfc-editor.org/rfc/rfc9727.html)).
A client finds the A2A endpoint, its agent card and its health route from the origin alone. Decision: ADR 0103.

- [The endpoint and its headers](api-catalog/endpoint.md)
- [The document and its relations](api-catalog/document.md), [rules](api-catalog/rules.md)
- [Configuration](api-catalog/configuration.md)
- [Example](api-catalog/example.md)
- [Where it is served](api-catalog/served.md)
- [What was checked](api-catalog/checked.md)

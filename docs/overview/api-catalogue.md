# The API catalogue

The A2A server serves a public catalogue at `/.well-known/api-catalog`, as [RFC 9727](https://www.rfc-editor.org/rfc/rfc9727.html) defines it. It needs no credential.

- **Format:** a Linkset (`application/linkset+json; profile="https://www.rfc-editor.org/info/rfc9727"`, arrays as in [RFC 9264](https://www.rfc-editor.org/rfc/rfc9264.html)).
- **Lists:** the A2A endpoint, its agent card and its health route.
- **Setting:** the optional key `a2a.catalog` sets what it lists.

Details: [the reference](../reference/api-catalog.md).

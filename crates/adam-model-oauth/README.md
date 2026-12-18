# adam-model-oauth

A `ModelCredentials` provider that signs a process in with the **OAuth 2.0 device grant** (RFC 8628) and renews its
token, so an agent can call a model endpoint that takes short-lived tokens from an issuer instead of a fixed key.

## Parts

- [Where it sits](docs/where-it-sits.md), [more](docs/where-it-sits-2.md)
- [API at a glance](docs/api-at-a-glance.md), [more](docs/api-at-a-glance-2.md)
- [Behaviour worth knowing](docs/behaviour-worth-knowing.md)
- [Features and environment, Tests](docs/features-and-environment.md)
- [See also, TLS provider](docs/see-also.md)

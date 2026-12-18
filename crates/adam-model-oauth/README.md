# adam-model-oauth

A `ModelCredentials` provider that signs a process in with the **OAuth 2.0 device grant** (RFC 8628) and renews its token. An agent can then call an endpoint that takes an issuer's short-lived tokens instead of a fixed key.

It adapts the credentials port of [`adam-model`](../adam-model/README.md) (ADR 0058). A client taking a provider ([`adam-model-responses`](../adam-model-responses/README.md) `with_credentials`) asks it for each call's headers. [`adam-service`](../adam-service/README.md) builds one from `MODEL_AUTH=device` and `MODEL_OAUTH_*`. A host that holds the person's session supplies its own. Issuer, client id and scope are settings.

![sign-in and renewal](docs/sign-in.svg)

## API

- `DeviceGrantSettings::new(issuer, client_id)`: `issuer` (`https`, or `http` on loopback), `scope` (`offline_access`), `renew_before` (60 s), `sign_in_wait` (120 s), `timeout` (30 s).
- `DeviceGrant::new(settings, prompt)` sends nothing. `start()` asks for the code in the background (Tokio runtime needed). `is_signed_in()`. Clones share one sign-in.
- `SignInPrompt`: `show(&SignInCode)`, `signed_in()`; never given a token. `LogPrompt` (default) logs a `WARN` with code and link, then an `INFO`.
- `SignInCode`: `user_code`, `verification_uri`, `verification_uri_complete`, `expires_in`.
- `OAuthConfigError`: `InvalidIssuer`, `EmptyClientId`, `Client`.

One feature: `aws-lc` (default, the TLS provider; a host with its own uses `default-features = false`). Variables are `adam-service`'s ([reference](../../docs/reference/environment.md)). [Behaviour](docs/behaviour.md), [tests](docs/tests.md).

# API at a glance (2)

| Item | What |
|---|---|
| `DeviceGrantSettings` | `issuer` (`https`, or `http` on a loopback address), `client_id`, `scope` (`offline_access`), `renew_before` (60 s), `sign_in_wait` (120 s), `timeout` (30 s); `DeviceGrantSettings::new(issuer, client_id)` |
| `DeviceGrant` | the provider: `new(settings, prompt) -> Result<_, OAuthConfigError>` (sends nothing), `start()` (asks for the code now, in the background; nothing outside a Tokio runtime), `is_signed_in()`; implements `ModelCredentials`. Clones share one sign-in. `Debug` shows the issuer's origin and the client id |
| `SignInPrompt` | how a code reaches the person: `show(&SignInCode)`, `signed_in()`. Never given a token |
| `LogPrompt` | the default prompt: a `WARN` log line with the code and the link, an `INFO` line once signed in |
| `SignInCode` | `user_code`, `verification_uri`, `verification_uri_complete`, `expires_in` |
| `OAuthConfigError` | `InvalidIssuer`, `EmptyClientId`, `Client`; `#[non_exhaustive]` |

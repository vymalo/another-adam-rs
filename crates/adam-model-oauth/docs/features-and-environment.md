# Features and environment

  rotate them. A renewal the issuer does not answer keeps the current token while it is valid. After a `401`
  (`rejected`), the token is renewed at the next call and the client retries once.
* **Only `Bearer`.** A token of another type (`DPoP`) signs the process out: proofs are a host's own provider.
* **Secrets.** The device code, the access token and the refresh token are `SecretString`s held in memory only:
  never in a file, a log, an error, the environment of a command or the journal. One process, one sign-in: two
  processes sharing a rotating refresh token would sign each other out.

## Features and environment

No Cargo features. The environment variables are `adam-service`'s (`MODEL_AUTH`, `MODEL_OAUTH_ISSUER`,
`MODEL_OAUTH_CLIENT_ID`, `MODEL_OAUTH_SCOPE`): [the reference](../../../docs/reference/environment.md).

## Tests

# adam-code-host-github

The GitHub adapter of the code-host ports of [`adam-workspace`](../adam-workspace/README.md): the REST
client that opens and finds pull requests, and the credentials of a GitHub App. It moved out of
`adam-workspace` so that a crate that only uses worktrees, `Environment` or `Confine` compiles neither
`reqwest` nor a TLS provider.

## Where it sits

An adapter crate, like `adam-store-postgres`. It depends on `adam-workspace` for the traits and the plain
types; `adam-workspace` does not depend on it. The coder ([`adam-coder`](../adam-coder/README.md)) is the
one consumer: it builds the `GitHub` host and, when the deployment names a GitHub App, a `GitHubApp`.

## API

| Item | What it is |
|---|---|
| `GitHub` | a `CodeHost` over the GitHub REST API (`GitHub::new(creds)`; `with_api_base` for GitHub Enterprise Server, `https://<host>/api/v3`, or a mock). Opens, finds and comments on pull requests, creates and finds repositories, reads checks, merges. The token of each call comes from the `GitCredentials` it was built with. |
| `GitHubApp` | a `GitCredentials`: signs the App's JWT (RS256), trades it for an installation token, keeps it until five minutes before it expires, one request however many callers wait. `GitHubApp::new` names the installation; `GitHubApp::discovering` finds the installation of each repository's owner. Wrap it in `HostScoped` so the host is checked before a token is minted. |
| `AppKey` | the App's private key, parsed once (`AppKey::from_pem`, PKCS#1 or PKCS#8), so a key that cannot be used is found at startup. |
| `AppOwners`, `Installation`, `MAX_CACHED_INSTALLATIONS` | which owners a discovering App acts for, one installation, and the size of the installation cache. |
| `testing::TestAppKey` | feature `test-util`: a generated RSA key and a JWT check, so no key is ever committed. |

Errors are `adam_workspace::WorkspaceError`, classified by `adam_error::Classify`: HTTP 429 and a 403 that
GitHub marks as a rate limit are `RateLimited` (with `retry_after`), 5xx and transport failures are
`Transient`. No message, source, `Debug` output or log line carries a token or a JWT.

```rust,no_run
# fn demo() -> Result<(), adam_workspace::WorkspaceError> {
use std::sync::Arc;
use adam_code_host_github::GitHub;
use adam_workspace::StaticToken;

let host = GitHub::new(Arc::new(StaticToken::from_env("GITHUB_TOKEN")?))?;
# let _ = host;
# Ok(()) }
```

## Features

| Feature | Default | What it adds |
|---|---|---|
| `test-util` | off | `testing::TestAppKey` for the tests of crates that use this one |

Dependencies of note: `reqwest` (with `rustls`) and `aws-lc-rs` (signs the JWT), which is why this is a crate of
its own.

## Environment variables

None are read here. The coder reads `GITHUB_TOKEN`, `GITHUB_APP_ID`, `GITHUB_APP_PRIVATE_KEY_PATH` and the
installation settings, and passes the values in (see [`adam-coder`](../adam-coder/README.md)). The test
`wiremock_compose` reads `ADAM_TEST_MOCK_GITHUB_URL`.

## Tests

`cargo nextest run -p adam-code-host-github` (90 tests, no network): `tests/github.rs` and
`tests/github_app.rs` run the client and the App against WireMock, and the unit tests of `src/github_app.rs`
check the JWT, the caches and the key parsing. `tests/wiremock_compose.rs` runs against the `mock-github`
service of `compose.yaml` when `ADAM_TEST_MOCK_GITHUB_URL` is set (`docker compose up -d --wait mock-github`),
and passes without doing anything otherwise. The port's own tests, and `MemoryCodeHost`, stay in
`adam-workspace`.

*Verified 2026-10-01 and 2026-10-03* against docs.github.com for the App's JWT and installation endpoints;
the details, and what is unverified, are in the module comment of `src/github_app.rs`.

## `GitHubRepoAccess`: what a person may do on a repository

An `adam_person::RepoAccess` (ADR 0072, the second slice). `may(token, owner, name, need)` sends `GET /repos/{owner}/{name}` with **the person's own token** and reads `permissions.pull` (for `Need::Read`) or `permissions.push` (for `Need::Write`) of the answer. It follows no redirect, takes 20 seconds at most and reads at most 256 KiB.

| Answer | Result |
|---|---|
| `200` with the permission, and the same `full_name` | `Ok(true)` |
| `200` without the permission, without `permissions`, or for another name | `Ok(false)` |
| `404`, `403`, `410`, a redirect, any other `4xx` | `Ok(false)`: a repository the person cannot see is the same answer as one that is not there |
| `401` | `Err(TokenRejected)` |
| a transport failure, a timeout, a `5xx`, a body that is not the answer | `Err(Unreachable)` |

The caller refuses on every case but the first. An owner or name that is not `A-Za-z0-9._-`, or is `.` or `..`, is never sent. The token appears in no error and no log. The API root is the deployment's (`GITHUB_API_URL`), so the token goes to one host. Tests: `src/person_access.rs`, on a mock.

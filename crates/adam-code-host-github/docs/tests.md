# Tests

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

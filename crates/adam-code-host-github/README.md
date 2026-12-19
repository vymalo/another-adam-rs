# adam-code-host-github

The GitHub adapter of the code-host ports of [`adam-workspace`](../adam-workspace/README.md): the REST client
that opens and finds pull requests, and a GitHub App's credentials. It left `adam-workspace` so a crate that
uses only worktrees, `Environment` or `Confine` compiles neither `reqwest` nor a TLS provider. The one
consumer is [`adam-coder`](../adam-coder/README.md).

| Item | What it is |
|---|---|
| `GitHub` | a `CodeHost` over the REST API (`GitHub::new(creds)`; `with_api_base` for Enterprise `https://<host>/api/v3` or a mock): pull requests, repositories, checks, merges, and **signed commits**: `create_signed_commit` (blobs only for non-text, trees of at most 100 entries, then a commit with no author or committer, so GitHub signs it as the App) and `move_branch` (fast-forward only, never forced) |
| `GitHubApp` | a `GitCredentials`: signs the App's RS256 JWT, trades it for an installation token (cached until five minutes before expiry). `new` names the installation; `discovering` finds each owner's. Wrap in `HostScoped` to check the host first |
| `BotIdentity` | `GitHubApp::bot_identity()`: the App's `<slug>[bot]` and its `<id>+<slug>[bot]@users.noreply.github.com` email, read from `GET /app` and `GET /users/<slug>[bot]` |
| `AppKey` | the private key, parsed once (`from_pem`), so a bad key fails at startup |
| `GitHubRepoAccess` | what a person may do on a repository: [details](docs/repo-access.md) |

Errors are `WorkspaceError`: 429 and a rate-limit 403 are `RateLimited` (with `retry_after`), 5xx and transport
failures `Transient`. No message, `Debug` or log carries a token or JWT.

Feature `test-util` adds `testing::TestAppKey` (a generated RSA key). The crate reads no environment variable; the
coder passes `GITHUB_TOKEN`, `GITHUB_APP_ID` and `GITHUB_APP_PRIVATE_KEY_PATH` in.
Tests: `cargo nextest run -p adam-code-host-github`, no network (WireMock; `ADAM_TEST_MOCK_GITHUB_URL` adds the
compose `mock-github`).

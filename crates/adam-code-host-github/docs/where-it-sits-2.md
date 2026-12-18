# Where it sits (2)

| Item | What it is |
|---|---|
| `GitHub` | a `CodeHost` over the GitHub REST API (`GitHub::new(creds)`; `with_api_base` for GitHub Enterprise Server, `https://<host>/api/v3`, or a mock). Opens, finds and comments on pull requests, creates and finds repositories, reads checks, merges. The token of each call comes from the `GitCredentials` it was built with. |
| `GitHubApp` | a `GitCredentials`: signs the App's JWT (RS256), trades it for an installation token, keeps it until five minutes before it expires, one request however many callers wait. `GitHubApp::new` names the installation; `GitHubApp::discovering` finds the installation of each repository's owner. Wrap it in `HostScoped` so the host is checked before a token is minted. |
| `AppKey` | the App's private key, parsed once (`AppKey::from_pem`, PKCS#1 or PKCS#8), so a key that cannot be used is found at startup. |
| `AppOwners`, `Installation`, `MAX_CACHED_INSTALLATIONS` | which owners a discovering App acts for, one installation, and the size of the installation cache. |
| `testing::TestAppKey` | feature `test-util`: a generated RSA key and a JWT check, so no key is ever committed. |

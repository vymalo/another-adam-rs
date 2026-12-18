# adam-code-host-github

The GitHub adapter of the code-host ports of [`adam-workspace`](../adam-workspace/README.md): the REST
client that opens and finds pull requests, and the credentials of a GitHub App. It moved out of
`adam-workspace` so that a crate that only uses worktrees, `Environment` or `Confine` compiles neither
`reqwest` nor a TLS provider.

## Parts

- [Where it sits, API](docs/where-it-sits.md), [more](docs/where-it-sits-2.md)
- [Features, Environment variables](docs/features.md)
- [Tests, `GitHubRepoAccess`: what a person may do on a repository](docs/tests.md), [more](docs/tests-2.md)

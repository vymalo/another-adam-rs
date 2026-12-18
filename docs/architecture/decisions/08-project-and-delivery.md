# Decisions: the project and its delivery

Hooks, configuration, docs, tests and releases. The text of each ADR is private to the maintainers; see the [index](../09-architecture-decisions.md).

| ADR | Title |
|---|---|
| 0029 | adam-rs has an operator |
| 0046 | The operator lives in the platform repository |
| 0048 | A benchmark harness for adam-coder and OpenCode |
| 0050 | Hooks around the agent loop, compiled first and programs second |
| 0079 | Docs for people and docs for agents live apart |
| 0080 | Helm 4 and Kubernetes 1.37, a hard cutover |
| 0084 | Releases are cut by release-please, and production pins a version |
| 0095 | The stronger tests check every adapter against one model, and run on `main` and `fix/tests/*`, not on every pull request |
| 0099 | adam is configured by a file, the environment overrides it, and the environment carries the secrets |
| 0100 | Docs follow Diátaxis, plain language and a context budget |
| 0101 | Only `tokio::sync`: no lock, once-cell or channel of `std` anywhere |
| 0102 | One image per class of binary: a slim `agent` image for folder agents |

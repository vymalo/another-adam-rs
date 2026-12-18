# `own.json`

Part of [own tasks](README.md). Take the fields from a candidate of `bench tasks mine` (`commit`, `base`, `testFiles`, `testCommandHint`) and add the test command you checked by hand.

```json
{
  "id": "demo-12", "repo": "demo", "clone": "demo",
  "commit": "<40 hex: the squash commit>", "base": "<40 hex: its first parent>",
  "language": "rust", "testCommand": "cargo test --locked -p demo",
  "toolchain": { "env": { "RUSTUP_TOOLCHAIN": "1.94.1" }, "run": ["rustup toolchain install 1.94.1 --profile minimal"] }
}
```

`clone` is a name in `tasks.clones` of your configuration.

`toolchain` is optional. `env` becomes `ENV` lines and `run` becomes `RUN` lines in the Dockerfile (as root, with network, at build time). They come after the repository is copied to `/app` and before git is configured. Put there what the tests need and the workspace image lacks: the pinned toolchain, and fetched dependencies (`cargo fetch`, `npm ci`), since the agent has no network.

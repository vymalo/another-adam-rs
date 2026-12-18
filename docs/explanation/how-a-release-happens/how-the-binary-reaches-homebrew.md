# How a release happens: how the binary reaches Homebrew

Part of [how a release happens](../how-a-release-happens.md).

A tag alone never reaches Homebrew. Only a GitHub release made by the release App goes on: the workflow reads the
App's own slug and accepts no other author. Then, in order:

1. The four archives and the signed checksums are attached to the release.
2. Homebrew installs the formula on Linux and macOS, arm64 and x86_64, and runs `adam-agent --version`.
3. Only then does the App open **one pull request** on [`vymalo/homebrew-tap`](https://github.com/vymalo/homebrew-tap)
   (branch `bot/adam-agent`) with `Formula/adam-agent.rb` and a README row.

A person merges it. A newer release rewrites the same branch; a version older than the tap's is never proposed.

A published archive is never replaced. If a release already has all its archives and signed checksums, a re-run builds nothing and tests what is there. A release holding only some stops for a person.

Risk: if GitHub's immutable releases are switched on, attaching assets after publishing fails, and the path must move
to a draft release first.

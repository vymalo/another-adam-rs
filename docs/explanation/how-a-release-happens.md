# How a release happens

For agents: [the files, the invariants and the evidence](../../.agents/docs/how-to/releases.md). To pin and check a
release, see [Deploy and check a release](../how-to/releases.md). The names and files of a release are in
[Release artifacts](../reference/release-artifacts.md).

adam-rs releases the way vaam-apps/vpay does ([ADR 0084](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0084-releases-are-cut-by-release-please-and-production-pins-a-version.md)).
Every merge to `main` still builds a `sha-<7>` image for development. A release is a version, `X.Y.Z`, cut on
purpose: one number for every crate, the image and the chart. Production deploys releases only.

```mermaid
sequenceDiagram
    autonumber
    participant Dev as Pull requests
    participant RP as release-please.yml
    participant Coder as coder.yml
    participant Rel as release.yml
    participant GH as ghcr.io
    participant Tap as vymalo/homebrew-tap

    Dev->>RP: merge to main (Conventional Commit titles)
    RP->>RP: open or update "chore: release main": changelog, versions, lockfiles, goldens
    Note over RP: CI runs on the release pull request
    RP->>RP: the release pull request merges: tag vX.Y.Z, GitHub release
    Coder->>GH: the merge commit, as for any commit: sha-XXXXXXX
    Rel->>Coder: wait until its image job passed on the tag's commit (a run no later push cancels)
    Rel->>GH: build with provenance and SBOM, push by digest
    Rel->>Rel: smoke-test that digest
    Rel->>GH: sign the digest, then tag X.Y.Z and X.Y
    Rel->>GH: push the chart X.Y.Z and sign it
    Rel->>Rel: build adam-agent on four runners, attach the archives and a signed SHA256SUMS to the release
    Rel->>Rel: install it with Homebrew on Linux and macOS, run it
    Rel->>Tap: open or update one pull request: Formula/adam-agent.rb and a README row
```

```mermaid
stateDiagram-v2
    [*] --> Unreleased: a feat or fix lands on main
    Unreleased --> Proposed: release-please opens the release pull request
    Proposed --> Proposed: more commits land, the pull request is updated
    Proposed --> Tagged: the release pull request merges
    Tagged --> Built: coder.yml passed on the commit, the image is built and smoke-tested
    Built --> Signed: cosign signs the digest
    Signed --> Published: X.Y.Z and X.Y name it, the chart is pushed and signed
    Tagged --> Stopped: coder.yml failed, or a check refused
    Stopped --> Tagged: fixed, release.yml re-run
    Published --> [*]
    Tagged --> BinariesBuilt: the release is the App's and published
    BinariesBuilt --> BinariesSigned: four archives, SHA256SUMS signed and attached
    BinariesSigned --> TapProposed: Homebrew installed it on four platforms, the tap pull request is open
    TapProposed --> [*]: a person merges the tap pull request
```

Never write a release pull request by hand. Merge it when you want the version it names.

The title of every pull request is a Conventional Commit, because it is the commit `main` keeps. The type picks the
number. Before 1.0, a `feat` moves the minor (`0.6.0`), and a `fix` or anything else moves the patch (`0.5.1`). A breaking
change (`feat!:`) moves the minor too. A `Release-As: X.Y.Z` footer in a commit picks another number.

## How the binary reaches Homebrew

A tag alone never reaches Homebrew. Only a GitHub release made by the release App goes on. That means a release that
release-please made when the release pull request merged: the workflow reads the App's own slug and accepts no other
author. The path then runs in this order:

1. The four archives and the signed checksums are attached to the release.
2. The formula is installed with Homebrew on Linux and macOS, arm64 and x86_64, and runs `adam-agent --version`.
3. Only then does the App open **one pull request** on [`vymalo/homebrew-tap`](https://github.com/vymalo/homebrew-tap)
   (branch `bot/adam-agent`) with `Formula/adam-agent.rb` and a row of the tap's README.

A person merges that pull request. A newer release rewrites the same branch, and a version older than the tap's is never
proposed.

A published archive is never replaced. A re-run of a release whose archives and signed checksums are all on the release
builds nothing and tests what is there. A release that holds only some of them stops for a person.

GitHub's immutable releases are a risk to this path. If they are switched on, attaching assets after the release is
published fails, and the path must move to a draft release first.

# Set up releases once (the owner)

Part of [deploy and check a release](../releases.md).

1. Create a GitHub App with repository permissions **Contents: read and write** and **Pull requests: read and write**,
   installed on this repository only.
2. Add two repository secrets: `RELEASE_PLEASE_APP_CLIENT_ID` (the **Client ID**, `Iv23li...`, not the numeric App ID)
   and `RELEASE_PLEASE_APP_PRIVATE_KEY`.
3. After the first release, make the package `another-adam-rs/charts/coder` public and check an anonymous pull.
4. For the Homebrew formula, install the App on `vymalo/homebrew-tap` too (Contents and Pull requests, read and
   write). The release must be authored by `<the App's slug>[bot]`, which the workflow reads from the App's token.

Until then `release-please.yml` fails at its first step and nothing is released. The tag must come from the App: a tag
made with the workflow's own token starts no workflow.

## Before you rely on this page

* `v0.6.0` was never published. Its `release.yml` smoke-tested against PostgreSQL 17, which the store has refused since ADR 0082 (it needs 18). A tag cannot be repaired, so the next release supersedes it. `ci.yml` now fails a pull request that names another PostgreSQL image than the pinned one.
* Since `v0.7.0` (2026-11-28) releases are published. The runs of `v0.26.0` and `v0.27.0` (2026-12-08) failed at
  their first job. The Homebrew install jobs passed on `v0.25.0`; the tap pull request, a `brew install` by hand and the
  signatures were not checked (2026-12-08).

# Deploy and check a release

For agents: [the procedure, the files and the evidence](../../.agents/docs/how-to/releases.md). To understand how a release
is cut, read [How a release happens](../explanation/how-a-release-happens.md). The artifact names are in
[Release artifacts](../reference/release-artifacts.md).

To deploy a release, pin its image by digest and install its chart. To trust it, check its signatures. No release is
published yet: see [Before you rely on this page](#before-you-rely-on-this-page).

## Which tag to deploy

| You run | Pin | Moves when |
|---|---|---|
| production | the image `X.Y.Z@sha256:<digest>`, the chart version `X.Y.Z` | you change the pin |
| a development cluster that follows `main` | `sha-<7>`, or the chart from `main` | the bump commit lands ([upgrade](upgrade-an-adam-deployment.md#how-the-tag-moves)) |

Install a release from the registry:

```sh
helm install coder oci://ghcr.io/vymalo/another-adam-rs/charts/coder --version X.Y.Z \
  -n another-agentic-system -f my-values.yaml \
  --set image.tag=X.Y.Z@sha256:<digest>
```

The digest is in the release run's summary, or read it from the registry
([the agent page](../../.agents/docs/how-to/releases.md#read-a-releases-digests)). The chart's own `image.tag` is already
`X.Y.Z`; the `--set` adds the digest, so a tag moved by hand could not change what runs.

## Check a release

```sh
cosign verify ghcr.io/vymalo/another-adam-rs/coder:X.Y.Z \
  --certificate-identity "https://github.com/vymalo/another-adam-rs/.github/workflows/release.yml@refs/tags/vX.Y.Z" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
```

The same command with `ghcr.io/vymalo/another-adam-rs/coder-signed:X.Y.Z` checks the signed variant of the coder image (the same Dockerfile built with the `signing` feature: a deployment that signs model calls runs it), with `ghcr.io/vymalo/another-adam-rs/agent:X.Y.Z` the slim agent image, and with `ghcr.io/vymalo/another-adam-rs/charts/coder:X.Y.Z` the chart. The image's provenance and
SBOM are in its index (`docker buildx imagetools inspect` with `--format '{{json .Provenance}}'` or `'{{json .SBOM}}'`).

## Check an `adam-agent` archive

To check one archive, verify the signed checksums, then the archive:

```sh
cosign verify-blob SHA256SUMS --bundle SHA256SUMS.sigstore.json \
  --certificate-identity "https://github.com/vymalo/another-adam-rs/.github/workflows/release.yml@refs/tags/vX.Y.Z" \
  --certificate-oidc-issuer https://token.actions.githubusercontent.com
sha256sum --check --ignore-missing SHA256SUMS
```

## Set up once (the owner)

1. Create a GitHub App with the repository permissions **Contents: read and write** and **Pull requests: read and
   write**, and install it on this repository only.
2. Add two repository secrets: `RELEASE_PLEASE_APP_CLIENT_ID` (the App's **Client ID**, `Iv23li...`, not its numeric
   App ID) and `RELEASE_PLEASE_APP_PRIVATE_KEY` (a private key of the App). These are vpay's names.
3. After the first release, make the package `another-adam-rs/charts/coder` public, and check an anonymous pull.
4. For the Homebrew formula, install the same App on `vymalo/homebrew-tap` too (Contents and Pull requests, read and
   write). Nothing else: the release must be authored by `<the App's slug>[bot]`, which the workflow reads from the
   App's token.

Until the App is set up, `release-please.yml` fails at its first step and nothing is released. The tag must come from
the App: a tag made with the workflow's own token starts no workflow.

## Before you rely on this page

The tag `v0.6.0` exists but was never published. Its `release.yml` ran the container smoke test against PostgreSQL 17.
The store has refused that version since ADR 0082 (it needs 18), so the run stopped before anything was pushed. A workflow runs from
its tag's own copy, so that tag cannot be repaired. The next release, cut from the pull request that fixed the pin,
supersedes it. `ci.yml` now fails a pull request whose workflows or `compose.yaml` name a PostgreSQL image other than
the one pinned by tag and digest.

No tag has been pushed. The Homebrew path has not run either: the four builds, the signing of `SHA256SUMS`, the
Homebrew installs and the tap pull request. It needs the App on the tap and a release with the new `--version`.

The App, the release pull request, the build and smoke tests on a tag, the signatures and the chart's first push have
not run. The release workflow checks each as it goes and stops rather than publish half.

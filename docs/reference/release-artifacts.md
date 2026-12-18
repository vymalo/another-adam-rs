# Release artifacts

For agents: [the files and the evidence](../../.agents/docs/how-to/releases.md#the-files). How a release is cut:
[How a release happens](../explanation/how-a-release-happens.md). Pin and check one: [Deploy and check a release](../how-to/releases.md).

A release `X.Y.Z` is these artifacts. There is no `latest`; a published `X.Y.Z` never moves.

| Artifact | Name | Signed |
|---|---|---|
| Image | `ghcr.io/vymalo/another-adam-rs/coder:X.Y.Z`, and `:X.Y` for the newest patch | cosign keyless; provenance and SBOM in the image |
| Agent image | `ghcr.io/vymalo/another-adam-rs/agent:X.Y.Z`, and `:X.Y`: `adam-agent` alone on distroless, for an agent that is only a folder (ADR 0102) | cosign keyless; provenance and SBOM |
| Chart | `oci://ghcr.io/vymalo/another-adam-rs/charts/coder`, version `X.Y.Z`, `image.tag` `X.Y.Z` | cosign keyless |
| `adam-agent` | `adam-agent_X.Y.Z_<os>_<arch>.tar.gz` on the GitHub release (linux, darwin; amd64, arm64); `brew install vymalo/tap/adam-agent` | `SHA256SUMS`, cosign keyless |
| Notes | GitHub release `vX.Y.Z` and `CHANGELOG.md`, from the commits since the last release | no |

[The `adam-agent` archives](release-artifacts/archives.md): platforms, linking, notarization.

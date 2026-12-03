# Release artifacts

For agents: [the files and the evidence](../../.agents/docs/how-to/releases.md#the-files). How a release is cut:
[How a release happens](../explanation/how-a-release-happens.md). How to pin and check one:
[Deploy and check a release](../how-to/releases.md).

A release `X.Y.Z` is these artifacts.

| Artifact | Name | Signed |
|---|---|---|
| Image | `ghcr.io/vymalo/another-adam-rs/coder:X.Y.Z`, and `:X.Y` for the newest patch of a minor | cosign, keyless; provenance and an SBOM in the image |
| Signed image | `ghcr.io/vymalo/another-adam-rs/coder-signed:X.Y.Z`, and `:X.Y`: the coder image built with the `signing` feature, so it signs every model call in process (a turn key or a certificate for each run) and refuses to start with no signing source; the plain `coder` image does not sign and refuses any signing setting | cosign, keyless; provenance and an SBOM in the image |
| Agent image | `ghcr.io/vymalo/another-adam-rs/agent:X.Y.Z`, and `:X.Y` for the newest patch of a minor: `adam-agent` alone, on distroless, for an agent that is only a folder ([ADR 0102](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0102-one-image-per-class-of-binary-a-slim-agent-image-for-folder-agents.md)) | cosign, keyless; provenance and an SBOM in the image |
| Chart | `oci://ghcr.io/vymalo/another-adam-rs/charts/coder`, version `X.Y.Z`, whose `image.tag` is `X.Y.Z` | cosign, keyless |
| `adam-agent` | `adam-agent_X.Y.Z_<os>_<arch>.tar.gz` on the GitHub release, for linux and darwin, amd64 and arm64, and `brew install vymalo/tap/adam-agent` | the `SHA256SUMS` file, cosign keyless |
| Notes | the GitHub release `vX.Y.Z` and `CHANGELOG.md`, from the commits since the last release | no |

There is no `latest`. A published `X.Y.Z` never moves.

## The `adam-agent` archives

A release also ships `adam-agent`, the binary that serves an agent folder, for people who do not run containers
(ANR-1203). The same workflow builds it on the same tag, after the same gate. A version therefore exists as an image, a
chart and a binary together, or the run says which one is missing.

| Archive | Built on | Linked |
|---|---|---|
| `adam-agent_X.Y.Z_linux_amd64.tar.gz` | GitHub-hosted Linux, x86_64 | static (musl) |
| `adam-agent_X.Y.Z_linux_arm64.tar.gz` | GitHub-hosted Linux, arm64 | static (musl) |
| `adam-agent_X.Y.Z_darwin_arm64.tar.gz` | GitHub-hosted macOS, Apple silicon | system libraries only |
| `adam-agent_X.Y.Z_darwin_amd64.tar.gz` | GitHub-hosted macOS, Intel | system libraries only |

The macOS archives are built on macOS runners because Apple's targets cannot be linked from Linux. They are not
notarized. Each archive holds the binary and the two licence files.

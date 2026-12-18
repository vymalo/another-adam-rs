# The `adam-agent` archives

The `adam-agent` archives are for people who do not run containers (ANR-1203). The same workflow builds them on the same tag
after the same gate. So a version exists as image, chart and binary together, or the run says which is missing.

| Archive | Built on | Linked |
|---|---|---|
| `..._linux_amd64`, `..._linux_arm64` | GitHub-hosted Linux, x86_64, arm64 | static (musl) |
| `..._darwin_arm64`, `..._darwin_amd64` | GitHub-hosted macOS, Apple silicon, Intel | system libraries only |

macOS archives are built on macOS runners (Apple's targets cannot be linked from Linux) and are not notarized. Each archive
holds the binary and the two licence files.

# The coder image

A folder agent that needs no toolchain runs from the much smaller [agent image](../agent/README.md) ([ADR 0102](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0102-one-image-per-class-of-binary-a-slim-agent-image-for-folder-agents.md)); this image still carries `adam-agent`.

`ghcr.io/vymalo/another-adam-rs/coder` is built from this directory, from the **repository root**:

```sh
docker buildx build -f docker/coder/Dockerfile .
```

**Two images come from this file.** The default build does **not sign model calls**: it is
`ghcr.io/vymalo/another-adam-rs/coder`, and it exits 78 on any `TURN_SIGNING_*` or `RUN_CERT_*` setting, naming it and
pointing at the signed image. `--build-arg SIGNING=true` builds `adam-coder` and `adam-agent` with `--features signing`
and is published as `ghcr.io/vymalo/another-adam-rs/coder-signed` with the same tags (`sha-<7>`, and the release's
`X.Y.Z` and `X.Y`): it signs every model call in process, with the process's turn key or a certificate for each run
(`RUN_CERT_*`), and exits 78 unless exactly one of the two is configured. The label `dev.vymalo.adam.signing` says
which one an image is; the other five binaries are the same in both. A signing deployment moves to `coder-signed`
(the chart does it by itself: `image.signedRepository`).

Stage 1 compiles seven binaries for `x86_64-unknown-linux-musl` on the pinned `rust:1.98-trixie` (with
`musl-tools`), so each is **statically linked** and starts in any x86-64 Linux image whatever its C library
([ADR 0053](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md)
decision 11). Every one sets `mimalloc` as its global allocator (`#[global_allocator]`), because musl's own
is slow under many threads:

| Binary | What it is |
|---|---|
| `adam-coder` | the entrypoint: the coder agent over A2A |
| `adam-agent` | any agent folder over A2A (`--entrypoint tini -- adam-agent`) |
| `adam-kube-exec` | runs one command in a run pod, for the coder |
| `adam-egress` | the HTTPS-only egress proxy of the run pods |
| `run-signer` | the loopback sidecar that signs a run's model requests with the run's own certificate (`MODEL_BASE_URL` at it with `MODEL_AUTH=injector`, ADR 0086); the signed image does that in process and needs none |
| `adam-git-sandbox` | the server that runs the coder's git where no secret is readable |
| `adam-git` | the relay that stands in for git and speaks to that server |

Stage 2 is the workspace image
(`ghcr.io/vymalo/another-agentic-images/workspace:${WORKSPACE_TAG}`) with the binaries in
`/usr/local/bin` and the pinned `github-mcp-server` (no devcontainer CLI and no container engine's client: ADR 0052). It runs as
uid 10001, keeps its files in `/work` and its entrypoint is `tini -- adam-coder`. The base stays a glibc
image because the tools in it need one; the binaries do not.

Static linking brings no certificates: the binaries that speak HTTPS (`adam-coder`, `adam-agent`,
`adam-kube-exec`) read the system's CA bundle, so an image that runs them without one cannot reach an HTTPS
gateway, GitHub or a git remote.

## Tests

| Script | What it checks |
|---|---|
| `test/static-smoke.sh <image>` | `file` says each binary is static, the image's default user is 10001, and each starts in `debian:bookworm-slim` and Alpine as uid 10001, ending on its configuration error (78; 64 for `adam-kube-exec`), never a loader error; `run-signer` is also started on loopback with a run-certificate configuration and stopped with SIGTERM, so its own bind and clean stop are proved in the image and not only its exit 78 |
| `test/container-smoke.sh <image>` | the coder starts under tini, serves A2A fail-closed and takes a task to completion against a stub model (needs a Postgres) |
| `test/agent-smoke.sh <image>` | the same image with `--entrypoint tini -- adam-agent` |
| `test/signing-smoke.sh <image>` | the signing rule of the build: the plain image exits 78 on each signing setting (naming it and `coder-signed`), the signed image exits 78 with no signing source and with two |
| `test/signing.sh` | sourced by the container and agent smoke tests: for a signed image it makes a throwaway Ed25519 turn key and the arguments that mount it, so the same scripts serve both images |
| `test/http-smoke.sh <base-url> <bearer-token>` | the HTTP+JSON binding, `/docs` and `/openapi.json` (run by the container and agent smoke tests) |
| `test/github-mcp-tools.sh` | the GitHub MCP server lists the coder's read tools over stdio, with no credential |

`.github/workflows/coder.yml` runs the build, `static-smoke.sh`, the other smoke tests and the compose
scenarios on the plain image, and the build, the static, signing and container smoke tests on the signed one
(`image-signed`); `image-push` pushes both on `main`, and `release.yml` signs and tags both. Deployment is in [`deploy/coder/README.md`](../../deploy/coder/README.md); the walk-through is
[`docs/how-to/deploy-the-coder.md`](../../docs/how-to/deploy-the-coder.md).

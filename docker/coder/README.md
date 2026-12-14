# The coder image

A folder agent that needs no toolchain runs from the much smaller [agent image](../agent/README.md) ([ADR 0102](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0102-one-image-per-class-of-binary-a-slim-agent-image-for-folder-agents.md)); this image still carries `adam-agent`.

`ghcr.io/vymalo/another-adam-rs/coder` is built from this directory, from the **repository root**:

```sh
docker buildx build -f docker/coder/Dockerfile .
```

**One image comes from this file.** adam signs no model call (the owner's decision of 2026-12-03): the person's envelope
and its binding travel with each call and the gateway checks them. The binaries exit 78 on any `TURN_SIGNING_*`,
`TURN_VERIFY_*` or `RUN_CERT_*` setting, naming it. The `coder-signed` image and the `run-signer` sidecar no longer exist.

Stage 1 compiles five binaries for `x86_64-unknown-linux-musl` on the pinned `rust:1.98-trixie` (with
`musl-tools`), so each is **statically linked** and starts in any x86-64 Linux image whatever its C library
([ADR 0053](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md)
decision 11). Every one sets `mimalloc` as its global allocator (`#[global_allocator]`), because musl's own
is slow under many threads:

| Binary | What it is |
|---|---|
| `adam-agent` | the entrypoint: one binary with profiles (ADR 0109). `ADAM_PROFILE=coder` is the coder agent over A2A (the chart and compose set it); the default, `chat`, is any agent folder over A2A |
| `adam-kube-exec` | runs one command in a run pod, for the coder |
| `adam-egress` | the HTTPS-only egress proxy of the run pods |
| `adam-git-sandbox` | the server that runs the coder's git where no secret is readable |
| `adam-git` | the relay that stands in for git and speaks to that server |

Stage 2 is the workspace image
(`ghcr.io/vymalo/another-agentic-images/workspace:${WORKSPACE_TAG}`) with the binaries in
`/usr/local/bin` and the pinned `github-mcp-server` (no devcontainer CLI and no container engine's client: ADR 0052). It runs as
uid 10001, keeps its files in `/work` and its entrypoint is `tini -- adam-agent`. The base stays a glibc
image because the tools in it need one; the binaries do not.

The base brings the ten language servers the coder's tools start (rust-analyzer, typescript-language-server, pyright, gopls,
the Dart server, taplo, yaml-language-server, vscode-json-language-server, bash-language-server with shellcheck,
docker-langserver and clangd; ADR 0044, ADR 0091) and a pinned CPython at `/opt/python`. The `image` job of
`coder.yml` runs the real-server tests in the built image and fails when one is missing.

Static linking brings no certificates: the binaries that speak HTTPS (`adam-agent`,
`adam-kube-exec`) read the system's CA bundle, so an image that runs them without one cannot reach an HTTPS
gateway, GitHub or a git remote.

## Tests

| Script | What it checks |
|---|---|
| `test/static-smoke.sh <image>` | `file` says each binary is static, the image's default user is 10001, and each starts in `debian:bookworm-slim` and Alpine as uid 10001, ending on its configuration error (78; 64 for `adam-kube-exec`), never a loader error |
| `test/container-smoke.sh <image>` | the coder starts under tini twice against a stub model (needs a Postgres): with the defaults it serves no standard A2A binding and no docs, with `A2A_BINDINGS=standard` and `A2A_DOCS=true` it serves both bindings fail-closed and takes a task to completion |
| `test/agent-smoke.sh <image>` | the same two starts of the image with `--entrypoint tini -- adam-agent` |
| `test/http-smoke.sh <base-url> <bearer-token>` | the HTTP checks of one start: `EXPECT_STANDARD=false` (default) asserts the card lists no interface and `/`, HTTP+JSON, `/docs`, `/openapi.json` and `/rpc` are not served; `EXPECT_STANDARD=true` asserts both bindings, the docs, 401 without a token and one task (run by the container and agent smoke tests) |
| `test/github-mcp-tools.sh` | the GitHub MCP server lists the coder's read tools over stdio, with no credential |

`.github/workflows/coder.yml` runs the build, `static-smoke.sh`, the other smoke tests and the compose
scenarios; `image-push` pushes the image on `main`, and `release.yml` signs and tags it (the image's signature, not a model-call signature). Deployment is in [`deploy/coder/README.md`](../../deploy/coder/README.md); the walk-through is
[`docs/how-to/deploy-the-coder.md`](../../docs/how-to/deploy-the-coder.md).

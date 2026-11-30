# 0102. One image per class of binary: a slim `agent` image for folder agents

Status: **Accepted** (2026-11-30). The owner, 2026-11-30, on seeing that the production chat agent's image is
`ghcr.io/vymalo/another-adam-rs/coder`: *"I noticed that chat-agent is using coder, why????? That's so dumb!"* The
evidence (what `adam-agent` needs at run time, the pins, the checks) is on the agent page:
[0102, the evidence](../../.agents/docs/decisions/0102-one-image-per-class-of-binary-a-slim-agent-image-for-folder-agents.md).

## Answer

There are two images, one per class of binary.

| Image | For | Base | Carries |
|---|---|---|---|
| `ghcr.io/vymalo/another-adam-rs/agent` (new) | an agent that is only a folder, served by `adam-agent` | distroless static, pinned by tag and digest | `adam-agent` and `tini`: two static files, CA certificates, no shell |
| `ghcr.io/vymalo/another-adam-rs/coder` (unchanged) | the coding agent and its run pods | the workspace image (Rust, Flutter, Node, git, language servers) | the seven binaries and `github-mcp-server` |

The coder image keeps `adam-agent`, so a consumer that runs a folder agent from it keeps working. The platform's default
image for a folder agent and a deployment's pin move to `agent` when their owners choose to.

## Context

`adam-agent` is one static binary. It needs no git, no toolchain, no workspace and no GitHub MCP server. It was shipped
in the coder image because that image was already built, so there was nothing else to publish ([ADR 0053](0053-sqlite-a-store-service-a-database-per-agent-and-a-static-coder.md)
decision 11 made the binaries static, which is what makes a smaller image possible). The cost is a base of several
gigabytes pulled, scanned and patched to serve a Markdown folder, and an attack surface of shells, compilers and git
in a pod that holds a model key.

## Decision

1. `docker/agent/Dockerfile` builds `adam-agent` for `x86_64-unknown-linux-musl` on the same pinned Rust builder as the
   coder, adds the static `tini` of Debian, and copies both onto `gcr.io/distroless/static-debian13:nonroot`, pinned by
   tag and digest. The user is `10001:10001`, as in the coder image, so a chart's or an operator's `securityContext` and
   volume ownership do not change. The entrypoint is `tini -- adam-agent`.
2. The image has no shell, so its smoke test (`docker/agent/test/smoke.sh`) reads `docker inspect` and the host's `/proc`
   instead of `docker exec`, and the Dockerfile runs the binary once in the build stage.
3. CI is a workflow of its own, `agent.yml`: lint, build, smoke test, and `sha-<7>` on main. A release builds, signs and
   tags it `X.Y.Z` and `X.Y` in two jobs of `release.yml`, with provenance, an SBOM and a keyless cosign signature, as
   the coder's ([ADR 0084](0084-releases-are-cut-by-release-please-and-production-pins-a-version.md)). Those jobs need
   the gate and nothing from the coder's jobs, so one image never blocks the other. The gate's contract with
   `coder.yml` is unchanged.
4. The Helm chart `deploy/coder` does not change. It deploys the coder, not a folder agent, so there is nothing to
   switch and no golden moves.
5. An agent folder that starts a local-process MCP server (`MCP_ALLOW_STDIO`) needs that server's runtime, which the slim
   image does not have. Such an agent uses an MCP server over HTTP, or keeps using the coder image or an image of its own
   built `FROM` the slim one.

## Consequences

- A folder agent's image is a few tens of megabytes instead of about three gigabytes.
- Two images to release: a consumer pins `agent:X.Y.Z@sha256:...` for folder agents and `coder:X.Y.Z@sha256:...` for the
  coder.
- The first publish creates a new GHCR package, whose visibility the owner sets (public, as the coder's); until then an
  anonymous pull fails.

## Amendments

None yet.

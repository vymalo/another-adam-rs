# 0102: the evidence, what adam-agent needs and the gates

For people: [0102. One image per class of binary](../../../docs/decisions/0102-one-image-per-class-of-binary-a-slim-agent-image-for-folder-agents.md),
which states the decision. Surveyed at `origin/main` `4330fef3` on 2026-11-30.

## What `adam-agent` needs at run time

| Need | Evidence | In the slim image |
|---|---|---|
| A static binary, no libc | `cargo build --target x86_64-unknown-linux-musl -p adam-agent`; `file` says statically linked (checked in the Dockerfile's build stage); `docker/coder/test/static-smoke.sh` already proves it starts in Alpine and Debian | yes |
| CA certificates | `cargo tree -p adam-agent` has `openssl-probe` (native roots) beside `webpki-roots`; the model gateway and HTTPS MCP servers are TLS | distroless static ships `ca-certificates` |
| No git, no workspace | `cargo tree -p adam-agent -e normal` has no `adam-workspace`, `adam-env-kubernetes` or `adam-git-sandbox`; `bin/adam-agent/src` has no `Command::new` | none |
| A reaper for children | hook programs (`adam-hook-exec`) and, when `MCP_ALLOW_STDIO` is set, MCP servers are child processes | `tini-static` of Debian trixie, `/usr/local/bin/tini` |
| A writable scratch directory | hooks run in a private temporary directory (`adam-hook-exec`) | `/tmp` of distroless (mode 1777), the working directory |
| The folder | `ADAM_AGENT_DIR` (`bin/adam-agent/src/main.rs`); read at startup | mounted by the deployment, `/etc/adam/agent` by convention |
| The optional config file | `/etc/adam/adam.yaml`, `ADAM_CONFIG`, `--config` ([ADR 0099](../../../docs/decisions/0099-adam-is-configured-by-a-file-and-the-environment-overrides-it-and-carries-the-secrets.md)) | mounted by the deployment |
| A database | `DATABASE_URL` (Postgres or MongoDB) | not in the image |
| A local-process MCP server's runtime (`node`, `npx`, `python`) | only with `MCP_ALLOW_STDIO=true`, off by default | **not there**: use an MCP server over HTTP, or build `FROM` the slim image |

## Pins

| Pin | Value | Verified |
|---|---|---|
| Builder | `rust:1.98-trixie@sha256:a8a5f0a1...` | the coder's, 2026-11-24 |
| Base | `gcr.io/distroless/static-debian13:nonroot@sha256:8ce6dd87e9823c5b48dcfb2c8604714ccb351ce59607327bcc4957448da279b5` | 2026-11-30, HEAD of `gcr.io/v2/distroless/static-debian13/manifests/nonroot` |
| `tini-static` | Debian trixie package `tini`, `/usr/bin/tini-static` | 2026-11-30, packages.debian.org/trixie/amd64/tini/filelist |

Move the base's tag and digest together, and say it in the pull request.

## Files and gates

| File | What |
|---|---|
| `docker/agent/Dockerfile`, `Dockerfile.dockerignore`, `README.md` | the image |
| `docker/agent/test/smoke.sh <image>` | no folder exits 78 and names `ADAM_AGENT_DIR`; no `sh`, `bash`, `git`, `cargo`, `node` in the image; both binaries static; the folder's card, fail-closed auth and a task to completion (`docker/coder/test/http-smoke.sh`, `EXPECT_REVISION` checks the baked commit); user `10001:10001`; tini is PID 1 and `adam-agent` its child; SIGTERM exits 0 within 15 s |
| `.github/workflows/agent.yml` | `lint the agent Dockerfile` (hadolint, shellcheck), `build and smoke-test the agent image` (Postgres 18.7 service; pushes `sha-<7>` on main only, cache scope `agent`) |
| `.github/workflows/release.yml` | `agent-image-build` and `agent-image-publish`: after `gate`, provenance `mode=max`, SBOM, digest-only push, smoke on the digest, cosign keyless, then `X.Y.Z` and `X.Y` by `registry-digest.sh` rules (a published tag is never moved). The gate's `JOB:` still names a `coder.yml` job: `sh tools/release/check-gate-job.sh` |

Verify a release: `cosign verify ghcr.io/vymalo/another-adam-rs/agent:X.Y.Z` with the identity of `release.yml` at the tag,
as for the coder ([how-to](../how-to/releases.md)).

Not changed on purpose: `docker/coder/Dockerfile`, `deploy/coder` (no folder-agent mode, so no golden moves for
another-agentic-platform's parity), `compose.yaml` (the `agent` service still runs from the coder image; its e2e scenarios
are the coder's).

# syntax=docker/dockerfile:1
#
# ghcr.io/vymalo/another-adam-rs/coder: the coder agent, the `coder` profile of `adam-agent` (bin/adam-agent over
# crates/adam-coder, ADR 0109), on the workspace toolchain image, and beside it the egress proxy for run pods
# (bin/adam-egress, entrypoint `tini -- adam-egress`) and the git sandbox
# (crates/adam-git-sandbox: the server `adam-git-sandbox`, entrypoint `tini -- adam-git-sandbox`, and the
# relay `adam-git` that stands in for git). Build from the REPOSITORY ROOT:
#
#   docker buildx build -f docker/coder/Dockerfile .
#
# One image comes from this file. adam signs no model call (ADR 0104, the owner's decision of 2026-12-03): the
# person's envelope and its binding travel with each call, and the gateway checks them. The binaries refuse any
# TURN_SIGNING_*, TURN_VERIFY_* or RUN_CERT_* setting (exit 78).
#
# The entrypoint is `tini -- adam-agent`, one binary with profiles (ADR 0109): `ADAM_PROFILE=coder` runs the coder
# (the chart sets it), and the default, `chat`, serves the agent folder mounted at ADAM_AGENT_DIR (compose.yaml,
# service `agent`). There is no `adam-coder` binary. An agent that is only a folder needs none of the
# toolchains here: docker/agent/Dockerfile is its slim image (ADR 0102), built from the same binary.
#
# Stage 1 compiles the five binaries (and `adam-kube-exec`, the client a run's commands use to run in a pod of
# their own, ADR 0019, `adam-egress`, the HTTPS-only proxy those pods reach the internet through, and
# `adam-git-sandbox` with `adam-git`, which run the coder's git where no secret is readable)
# for `x86_64-unknown-linux-musl`, statically linked (ADR 0053 decision 11), so they start in any x86-64
# Linux image whatever its C library: the bench starts the coder from each task image (ADR 0052
# decision 10). Stage 2 is the workspace image (Rust, Flutter/Dart, Node, git, tini) with the binaries
# added; the base stays a glibc image because the binaries no longer care, and the tools in it do.

# Rust builder, pinned by tag and digest.
# Verified 2026-11-24: HEAD on registry-1.docker.io/v2/library/rust/manifests/1.98-trixie
# (OCI index accept header) returned this docker-content-digest; the tag
# 1.98.1-trixie has the same digest. The workspace's rust-version is 1.98.
# Written inline in FROM (not through an ARG) so hadolint can see the tag.

# The official GitHub MCP server (github.com/github/github-mcp-server), v1.12.2, built here from its source at the
# pinned commit with a current Go toolchain: the coder reads GitHub through it, read-only
# (crates/adam-coder/agent/mcp.json, ADR 0009). The published v1.12.2 binary was built with Go 1.27.1 and links
# golang.org/x/net v0.55.0 and golang.org/x/text v0.37.0, which carry fixable HIGH findings (the newest release,
# v2.3.0, still links x/net v0.61.0), so this stage builds it with Go 1.27.5 and moves x/net to v0.64.0 (CVE-2026-78661, CVE-2026-97044, -97047, -97048, -97049, -97053;
# `go get` takes x/text to v0.43.0, the version x/net asks for). Drop the `go get` when a release carries them. The result is a static binary
# (CGO_ENABLED=0, no libc) at /server/. The tag v1.12.2 is commit 85598ba6e1256f7ebf4867b95d63b833c4549264 (verified
# 2026-12-07, git clone of the tag); the tool list is the one of that tag, which the build below still runs over stdio.
# The UI assets of the upstream image (MCP apps) are not built: the coder uses the tools only.
# Go builder pinned by tag and digest (library/golang 1.27.5-trixie, Docker Hub registry API, verified 2026-12-16).

# Tag of the runtime base image, of the form <rust toolchain>-<sha7>: immutable,
# published by vymalo/another-agentic-images (merged in #7 as bc97d51). Deployments
# pin an immutable tag, never `latest`. Bump it when that image changes (the tag
# of its newest build on main), together with anything here that depends on it.
# Anonymous pull verified 2026-12-23: the manifest request for this tag with an
# anonymous ghcr.io token returned 200 and sha256:ace24c9e635e3561a72f45a8ece787e200178dee241eee7dc9332d65db850eb7
# (a single linux/amd64 manifest). The signature of the previous tag was verified on 2026-12-08, with cosign
# 2.5.3 (keyless: the image is signed by the workflow that built it, vymalo/another-agentic-images#36); CI's
# `workspace-signature` job verifies this one:
#   cosign verify ghcr.io/vymalo/another-agentic-images/workspace:1.100.0-6fde59f \
#     --certificate-identity https://github.com/vymalo/another-agentic-images/.github/workflows/workspace.yml@refs/heads/main \
#     --certificate-oidc-issuer https://token.actions.githubusercontent.com
# The image's config has
# /opt/obscura/bin on PATH (obscura, a headless browser, vymalo/another-agentic-images#11) and
# the package caches under /cache (CARGO_HOME=/cache/cargo; pnpm by its own config
# file; vymalo/another-agentic-images#12, ADR 0040), and the language servers of the coder's
# language-server tools (ADR 0044, slice 17; ADR 0091). This tag is the merge of
# vymalo/another-agentic-images#53 (commit 6fde59f, 2026-12-23): no Markdown language server, which no tool here uses, and so
# no `domutils` 3.2.2, which only that server needed (HIGH: CVE-2026-145164 and CVE-2026-145165). It keeps Go 1.27.5 at /opt/go
# (#47, commit e0ada7d, 2026-12-16) and what #43 (commit ad9df5b, 2026-12-10) added: the six language servers of ADR 0091 (taplo,
# yaml-language-server, vscode-json-language-server, bash-language-server with shellcheck, docker-langserver and clangd,
# #41) and a pinned CPython 3.14.11 at /opt/python (#42). It keeps Debian 13.8 with `apt-get upgrade` and no
# pnpm release (corepack fetches a project's own on first use), and it ships no npm and no npx
# (vymalo/another-agentic-images#35). Trivy 0.70.0 finds no fixable HIGH or CRITICAL finding in it, down from 212 in
# 1.98.1-8c297d3: the 20 that remained in 1.100.0-1fe0b7d were the `tar` 7.5.22 that npm bundled. The same build is
# the chart's run pod image (`deploy/coder/values.yaml`, by tag and digest): move both together.
ARG WORKSPACE_TAG=1.100.0-6fde59f

FROM rust:1.98-trixie@sha256:a8a5f0a1e5fe7dfe1d352591e4a1c7dd2c08fd70475cae872cf3458ba0df0546 AS build
WORKDIR /src
# The musl target and its C compiler: `musl-gcc` builds the C sources of aws-lc-sys and mimalloc, the
# global allocator of every binary (ADR 0053 decision 11). `protoc` is vendored and runs on this build
# host, so it is not cross-compiled. `file` checks the result below.
# hadolint ignore=DL3008
RUN apt-get update \
 && apt-get install -y --no-install-recommends file musl-tools \
 && rm -rf /var/lib/apt/lists/* \
 && rustup target add x86_64-unknown-linux-musl
ENV CC_x86_64_unknown_linux_musl=musl-gcc
# The workspace is `crates/*` and `bin/*`, so every member's manifest is needed to
# resolve the lockfile even though only the five binaries are built. Only a C compiler is needed
# (aws-lc-sys uses its pregenerated sources; the vendored protoc covers a2a-pb), here the musl one.
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY bin bin
# The commit the image is built from (CI passes the commit sha): `option_env!` bakes it into the five binaries, which say
# it on their card as the version's build metadata (`0.1.0+<first 7>`) and in `build/v1` (ADR 0028). A build
# without it says `unknown`. Declared after the COPYs so that it never invalidates them.
ARG ADAM_BUILD_REVISION=
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked --target x86_64-unknown-linux-musl \
      -p adam-agent --bin adam-agent \
      -p adam-env-kubernetes --bin adam-kube-exec -p adam-egress --bin adam-egress \
      -p adam-git-sandbox --bin adam-git-sandbox --bin adam-git \
 && install -D -m 0755 target/x86_64-unknown-linux-musl/release/adam-agent /out/adam-agent \
 && install -D -m 0755 target/x86_64-unknown-linux-musl/release/adam-kube-exec /out/adam-kube-exec \
 && install -D -m 0755 target/x86_64-unknown-linux-musl/release/adam-egress /out/adam-egress \
 && install -D -m 0755 target/x86_64-unknown-linux-musl/release/adam-git-sandbox /out/adam-git-sandbox \
 && install -D -m 0755 target/x86_64-unknown-linux-musl/release/adam-git /out/adam-git \
 && file /out/adam-agent /out/adam-kube-exec /out/adam-egress /out/adam-git-sandbox /out/adam-git \
      > /tmp/binaries.file \
 && test "$(grep -Ec 'statically linked|static-pie linked' /tmp/binaries.file)" = 5

FROM golang:1.27.5-trixie@sha256:0927a69e8e51ee2a7c8a9eebd81faf0dc9b363f3192a7e84f8c9b41635565f3c AS github-mcp
ARG GITHUB_MCP_VERSION=v1.12.2
ARG GITHUB_MCP_COMMIT=85598ba6e1256f7ebf4867b95d63b833c4549264
WORKDIR /src
RUN git clone --quiet https://github.com/github/github-mcp-server . \
 && git checkout --quiet "$GITHUB_MCP_COMMIT" \
 && go get golang.org/x/net@v0.64.0 \
 && CGO_ENABLED=0 go build -trimpath \
      -ldflags="-s -w -X main.version=$GITHUB_MCP_VERSION -X main.commit=$GITHUB_MCP_COMMIT -X main.date=1970-01-01T00:00:00Z" \
      -o /server/github-mcp-server ./cmd/github-mcp-server

FROM ghcr.io/vymalo/another-agentic-images/workspace:${WORKSPACE_TAG}

LABEL org.opencontainers.image.source="https://github.com/vymalo/another-adam-rs" \
      org.opencontainers.image.description="adam-agent: ADAM_PROFILE=coder is the coding task to verified pull request over A2A; the default profile, chat, serves any agent folder over A2A" \
      org.opencontainers.image.licenses="MIT OR Apache-2.0"

# hadolint ignore=DL3066
USER root
# The Debian packages of the base are upgraded at build time: the base is rebuilt on its own schedule, and a fixed
# linux-libc-dev, krb5, openssl, apt, libpcre2, libzstd1 or zlib1g that is already in the archive must not wait for it.
# hadolint ignore=DL3005,DL3008
RUN apt-get update \
 && apt-get upgrade -y --no-install-recommends \
 && apt-get clean \
 && rm -rf /var/lib/apt/lists/*
# The five binaries are static (x86_64-unknown-linux-musl): they carry their own C library and need no
# loader from this base or from a task image that runs them (ADR 0053 decision 11). The paths do not change.
COPY --from=build /out/adam-agent /out/adam-kube-exec /out/adam-egress /out/adam-git-sandbox /out/adam-git /usr/local/bin/
COPY --from=github-mcp /server/github-mcp-server /usr/local/bin/github-mcp-server
# The tools a run pod gets (ADR 0019): the chart's init container copies /opt/adam/bin/* into an emptyDir that the
# run container mounts read-only at the same path. `adam-exec` is the script adam-env-kubernetes ships (one
# source); the pod's image need not carry it. Nothing else is there: the coder brings no agent binary into a run
# (ADR 0038). The OpenCode CLI of the base image stays on PATH, for people and for repositories that want it.
COPY --chmod=0755 crates/adam-env-kubernetes/src/adam-exec.sh /opt/adam/bin/adam-exec
# /work holds mirrors and worktrees; the deployment mounts a volume there. WORKSPACE_ROOT is not set here: it is a
# `coder` setting, so the default profile, `chat`, would refuse the image's own environment (ADR 0109), and the
# coder's default for it is /work. The
# base image already creates it owned by uid 10001, as does this line for a
# base that does not.
RUN install -d -o 10001 -g 10001 /work
# MCP_ALLOW_STDIO is **not** set here: the image carries two profiles, and only the coder may start
# local-process MCP servers if its deployment says so (the chart and compose.yaml still set it for one
# release); the `chat` profile refuses such servers unless its own deployment opts in. The coder's
# shipped mcp.json no longer starts one: it reads `github-mcp-server http`, which the deployment runs as a
# sidecar from this same image (the chart's `githubMcp`, the `github-mcp` service of compose.yaml) and which
# holds no credential (ADR 0017, D4). The binary stays in the image for that, and for the stdio listing test.
ENV LISTEN_ADDR=0.0.0.0:8080 \
    RUST_LOG=info \
    OPENCODE_DISABLE_AUTOUPDATE=1

# The runtime user of the workspace image (uid/gid 10001, `agent`).
USER 10001
WORKDIR /work
EXPOSE 8080

# Smoke test in a login shell as uid 10001: the binaries start and reject an
# empty environment (they fail closed) instead of crashing, adam-agent names the
# folder it needs (and, with ADAM_PROFILE=coder, refuses the way the coder does), adam-egress exits 78 for want of an allow-list, adam-git-sandbox exits 78 for want of
# its socket and root, adam-git (the relay that stands in for git, and never runs it itself) says that it
# has no socket and exits 78, and the tools the agent
# shells out to are on PATH. The GitHub MCP server
# is there, runs, and lists the twelve read tools of the coder's allow-list over stdio with no
# credential (a missing name would stop the coder at startup). The run pod's tools are in
# /opt/adam/bin (adam-exec only: no OpenCode link, ADR 0038), and adam-kube-exec rejects an empty
# command line.
# obscura comes with the base; it is checked because the coder's instructions name it.
# The retired signing settings (ADR 0104): the binaries refuse them and say so.
RUN --mount=type=bind,source=docker/coder/test/github-mcp-tools.sh,target=/tmp/github-mcp-tools.sh \
    bash -lc 'set -e; \
      code=0; out="$(env -i PATH="$PATH" ADAM_PROFILE=coder TURN_SIGNING_KEY_FILE=/nope adam-agent 2>&1)" || code=$?; \
      test "$code" = 78; \
      echo "$out" | grep -q "TURN_SIGNING_KEY_FILE is set, but adam no longer signs model calls"; \
      code=0; out="$(env -i PATH="$PATH" RUN_CERT_ISSUER=broker adam-agent 2>&1)" || code=$?; \
      test "$code" = 78; \
      echo "$out" | grep -q "RUN_CERT_ISSUER is set, but adam no longer signs model calls"; \
      test "$(id -u)" = 10001; \
      command -v adam-agent adam-kube-exec adam-egress adam-git-sandbox adam-git git opencode tini github-mcp-server obscura; \
      github-mcp-server --version | grep -q "v1.12.2"; \
      test -x /opt/adam/bin/adam-exec; \
      test ! -e /opt/adam/bin/opencode; \
      test "$(ls /opt/adam/bin)" = adam-exec; \
      out="$(adam-kube-exec 2>&1 || true)"; \
      echo "$out" | grep -q "expected run or shell"; \
      sh /tmp/github-mcp-tools.sh; \
      out="$(env -i PATH="$PATH" ADAM_PROFILE=coder adam-agent 2>&1 || true)"; \
      echo "$out" | grep -q "invalid configuration"; \
      out="$(env -i PATH="$PATH" adam-agent 2>&1 || true)"; \
      echo "$out" | grep -q "ADAM_AGENT_DIR is required"; \
      code=0; out="$(env -i PATH="$PATH" adam-egress 2>&1)" || code=$?; \
      test "$code" = 78; \
      echo "$out" | grep -q "invalid configuration"; \
      code=0; out="$(env -i PATH="$PATH" adam-git-sandbox 2>&1)" || code=$?; \
      test "$code" = 78; \
      echo "$out" | grep -q "invalid configuration"; \
      code=0; out="$(env -i PATH="$PATH" adam-git status 2>&1)" || code=$?; \
      test "$code" = 78; \
      echo "$out" | grep -q "GIT_SANDBOX_SOCKET"'

# tini as PID 1 reaps the shells and git processes the agent spawns and
# forwards SIGTERM, which starts a graceful shutdown.
ENTRYPOINT ["tini", "--", "adam-agent"]

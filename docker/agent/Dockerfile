# syntax=docker/dockerfile:1
#
# ghcr.io/vymalo/another-adam-rs/agent: `adam-agent` and nothing else, for an agent that is only a folder
# (instructions, card, skills and MCP servers as files; ADR 0102). Build from the REPOSITORY ROOT:
#
#   docker buildx build -f docker/agent/Dockerfile .
#
# The coder image (docker/coder/Dockerfile) carries the same binary with the toolchains the `coder` profile needs
# (ADR 0109: one binary with profiles); this image is for the agents that need no toolchain, no git and no workspace,
# and runs the default profile, `chat`. The entrypoint is `tini -- adam-agent`, the folder is
# mounted at ADAM_AGENT_DIR (default /etc/adam/agent in the examples) and the optional file at /etc/adam/adam.yaml.
#
# Stage 1 compiles the one binary for `x86_64-unknown-linux-musl`, statically linked with mimalloc, as in the coder
# image (ADR 0053 decision 11), and takes the static `tini` of Debian. It also runs the binary once, because the
# final image has no shell to run a smoke test in. Stage 2 is distroless static: CA certificates, tzdata and
# /etc/passwd, no shell, no package manager, no libc.

# Rust builder, pinned by tag and digest: the same as docker/coder/Dockerfile (verified 2026-11-24, see there).
FROM rust:1.98-trixie@sha256:a8a5f0a1e5fe7dfe1d352591e4a1c7dd2c08fd70475cae872cf3458ba0df0546 AS build
SHELL ["/bin/bash", "-o", "pipefail", "-c"]
WORKDIR /src
# `tini` of Debian trixie ships `/usr/bin/tini-static` (verified 2026-11-30, packages.debian.org/trixie/amd64/tini).
# hadolint ignore=DL3008
RUN apt-get update \
 && apt-get install -y --no-install-recommends file musl-tools tini \
 && rm -rf /var/lib/apt/lists/* \
 && rustup target add x86_64-unknown-linux-musl
ENV CC_x86_64_unknown_linux_musl=musl-gcc
COPY Cargo.toml Cargo.lock ./
COPY crates crates
COPY bin bin
# The commit the image is built from (CI passes the commit sha), as in the coder image (ADR 0028).
ARG ADAM_BUILD_REVISION=
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/src/target \
    cargo build --release --locked --target x86_64-unknown-linux-musl -p adam-agent --bin adam-agent \
 && install -D -m 0755 target/x86_64-unknown-linux-musl/release/adam-agent /out/adam-agent \
 && install -D -m 0755 /usr/bin/tini-static /out/tini \
 && file /out/adam-agent /out/tini > /tmp/binaries.file \
 && test "$(grep -Ec 'statically linked|static-pie linked' /tmp/binaries.file)" = 2
# The binary starts and fails closed: with no agent folder it names the variable it needs (exit 78).
RUN code=0; out="$(env -i /out/adam-agent 2>&1)" || code=$?; \
    test "$code" = 78 && echo "$out" | grep -q "ADAM_AGENT_DIR is required"; \
    /out/tini --version

# distroless/static-debian13:nonroot, pinned by tag and digest of its index (amd64 and arm64). Verified 2026-11-30:
# a HEAD of gcr.io/v2/distroless/static-debian13/manifests/nonroot returned this docker-content-digest.
FROM gcr.io/distroless/static-debian13:nonroot@sha256:8ce6dd87e9823c5b48dcfb2c8604714ccb351ce59607327bcc4957448da279b5

LABEL org.opencontainers.image.source="https://github.com/vymalo/another-adam-rs" \
      org.opencontainers.image.description="adam-agent: any agent folder over A2A (static binary on distroless, no toolchains)" \
      org.opencontainers.image.licenses="MIT OR Apache-2.0"

COPY --from=build /out/adam-agent /out/tini /usr/local/bin/
# The same uid as the coder image, so a deployment's securityContext and volume ownership do not change.
USER 10001:10001
WORKDIR /tmp
ENV LISTEN_ADDR=0.0.0.0:8080 \
    RUST_LOG=info
EXPOSE 8080

# tini as PID 1 reaps the hook programs the agent may start and forwards SIGTERM, which starts a graceful shutdown.
ENTRYPOINT ["/usr/local/bin/tini", "--", "/usr/local/bin/adam-agent"]

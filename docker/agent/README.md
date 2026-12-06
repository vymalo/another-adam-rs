# The agent image

`ghcr.io/vymalo/another-adam-rs/agent` serves one agent folder with `adam-agent`, and nothing else. It is for an agent
that is only a folder: no toolchain, no git, no workspace. Decision: [ADR 0102](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0102-one-image-per-class-of-binary-a-slim-agent-image-for-folder-agents.md).
The coding agent and everything that needs a workspace stays in [the coder image](../coder/README.md), which still
carries `adam-agent` too.

```sh
docker buildx build -f docker/agent/Dockerfile .      # from the repository root
docker run --rm -p 8080:8080 \
  -v "$PWD/dev/agents/assistant/agent:/etc/adam/agent:ro" \
  -e ADAM_AGENT_DIR=/etc/adam/agent -e DATABASE_URL=... -e MODEL_BASE_URL=... -e MODEL_API_KEY=... -e MODEL=... \
  -e A2A_BEARER_TOKENS=... -e PUBLIC_URL=http://127.0.0.1:8080/ \
  ghcr.io/vymalo/another-adam-rs/agent:sha-<7>
```

| What | Value |
|---|---|
| Base | `gcr.io/distroless/static-debian13:nonroot`, by tag and digest: CA certificates, tzdata, no shell |
| Files | `/usr/local/bin/adam-agent` (static, musl, mimalloc) and `/usr/local/bin/tini` (static) |
| User | `10001:10001`, as in the coder image; working directory `/tmp` |
| Entrypoint | `tini -- adam-agent`; `LISTEN_ADDR=0.0.0.0:8080`, port 8080 |
| Folder, config | `ADAM_AGENT_DIR` (mount it read-only), optionally `/etc/adam/adam.yaml` |

The image has no shell: to look inside, use `docker create` and `docker cp`. A folder whose `mcp.json` starts a
local-process server (`MCP_ALLOW_STDIO=true`) needs that server's runtime, which is not here: use an MCP server over
HTTP, or build an image `FROM` this one.

`test/smoke.sh <image>` is the container smoke test (needs docker, python3, curl, jq and a Postgres); it starts the image with the defaults (no standard A2A binding, no docs) and again with `A2A_BINDINGS=standard` and `A2A_DOCS=true`; CI runs it in
`.github/workflows/agent.yml`, and a release runs it on the pushed digest.

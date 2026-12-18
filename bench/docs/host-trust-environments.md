# Environments and tokens

Part of [what the host trusts](what-the-host-trusts.md).

| What | How |
|---|---|
| the environment of a host git | an allow-list: `PATH`, locale, temp directory. No model key, proxy or credential. The clone and fetch of the upstream tasks run in it too (`lib/upstream.mjs`), so an upstream cannot see the key |
| the environment of a `docker` child | one allow-list everywhere (`dockerEnv` in `lib/containers.mjs`): `PATH`, `HOME`, `DOCKER_HOST`, `DOCKER_CONTEXT`, `DOCKER_CONFIG`, `DOCKER_TLS_VERIFY`, `DOCKER_CERT_PATH`, `XDG_RUNTIME_DIR`, `TMPDIR`, `SSL_CERT_FILE`, `SSL_CERT_DIR`. Paths and flags only, never a secret; a proxy variable is out because it can carry a password |
| the environment of the host's `ip` | the same allow-list (`Stack.meterHostAddress`): a compose call starts it to find the meter's address |
| a token | never on a command line: the coder's settings are in a 0600 file removed once the coder exists; OpenCode's configuration goes in on stdin |

The stack's compose calls and host containers, `bench tasks` and every `bench doctor` probe use the `docker` allow-list. So the model's key and the rest of the harness's environment cannot reach a container with `-e`, a crash dump or `ps e`.

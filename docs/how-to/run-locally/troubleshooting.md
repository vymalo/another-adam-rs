# Run locally: troubleshooting

Part of [run it locally](../run-locally.md).

| Symptom | Likely cause |
|---|---|
| the container exits 78 | a configuration or agent-folder problem; the log names the variable or `path:line` |
| the container exits 69 | Postgres is not reachable yet, or at all |
| `401` on every call | a missing or wrong `Authorization: Bearer dev-token` (no token, no server, by design) |
| the model mock answers `404 off_script` | a request left the script, on purpose, so a wandering run fails loudly ([scripted models](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/reference/dev-stack.md#scripted-models)) |

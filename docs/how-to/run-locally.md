# Run it locally

Everything runs on your machine with Docker Compose, against **mocks**: a scripted model, a fake GitHub and a local
git server. Every credential in the file is a dummy. The same task takes the same steps and ends in a pull request.

Needs Docker with Compose v2. The first `--build` takes minutes. To skip it, set `CODER_IMAGE` to a published `ghcr.io/vymalo/another-adam-rs/coder` tag (`image.tag` in
`deploy/coder/values.yaml`) and pass `--no-build`.

```sh
docker compose --profile app up -d --build --wait   # databases, mocks, git server, the coder, the general agent
docker compose up -d --wait                         # or only databases and mocks, for `cargo test`
docker compose down -v                              # stop and forget all state
```

| Service | Where | What |
|---|---|---|
| `coder` | `http://127.0.0.1:8080/` | the coder, bearer token `dev-token` |
| `agent` | `http://127.0.0.1:8084/` | the general agent (`adam-agent`), same token |
| `postgres`, `mongodb`, `redis` | `:5432`, `:27017`, `:6379` | the databases |
| `mock-openai`, `mock-github`, `mock-github-mcp`, `mock-image-mcp`, `git-server` | `:8081`, `:8082`, `:8085`, `:8086`, `:8083` | the mocks |

All services: [the local stack](../reference/dev-stack.md).

* [Send the coder a task](run-locally/send-the-coder-a-task.md)
* [Change what an agent says](run-locally/change-what-an-agent-says.md)
* [Run a binary on the host](run-locally/run-a-binary-on-the-host.md)
* [Two stacks side by side](run-locally/two-stacks-side-by-side.md)
* [Troubleshooting](run-locally/troubleshooting.md)

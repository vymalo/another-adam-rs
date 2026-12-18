# Run locally: run a binary on the host

Part of [run it locally](../run-locally.md). Start only the databases and mocks, then:

```sh
export DATABASE_URL=postgres://postgres:postgres@127.0.0.1:5432/adam_test
export MODEL_BASE_URL=http://127.0.0.1:8081/v1 MODEL_API_KEY=mock-api-key MODEL=mock-model
export GITHUB_API_URL=http://127.0.0.1:8082 GITHUB_TOKEN=dev-github-token
export A2A_BEARER_TOKENS=dev-token PUBLIC_URL=http://127.0.0.1:8080/
ADAM_PROFILE=coder cargo run -p adam-agent
```

`MODEL=mock-model` gives canned text (no tool call, no pull request); `mock-coder` runs the script. `ROLE=control-plane`
and `ROLE=worker` over one `DATABASE_URL` (different `LISTEN_ADDR`) split the halves. All variables:
[environment](../../reference/environment.md). Real model and GitHub: the
live smoke test in the [coder README](../../../crates/adam-coder/README.md).

With no database server: `export DATABASE_URL=sqlite:///tmp/adam.sqlite` and `ROLE=all`. The file holds one process
([store adapters](../../reference/store-adapters.md)). A role that runs workers still needs the model and
GitHub variables.

How a *live* model behaves with these instructions is *unverified*: the mocks prove what the model is sent, not what
it says.

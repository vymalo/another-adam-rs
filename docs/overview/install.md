# Install adam-agent

`adam-agent` is one binary that serves an agent folder over A2A. On macOS or Linux (arm64 or x86_64):

```sh
brew install vymalo/tap/adam-agent
```

It needs:

- **An agent folder**: a directory with `agent/instructions.md` ([the smallest agent](../how-to/write-an-agent/the-smallest-agent.md)).
- **A model endpoint** that speaks the OpenAI API, and its key.
- **A bearer token** your client presents.

No database server: `DATABASE_URL=sqlite://<file>` keeps the runs in one file.

```sh
mkdir -p my-agent/agent && printf -- '---\nname: chat\ndescription: A chat assistant.\n---\nYou are a helpful assistant.\n' > my-agent/agent/instructions.md
ADAM_AGENT_DIR=my-agent DATABASE_URL="sqlite://$PWD/adam.db" MODEL_BASE_URL=https://your-gateway.example/v1 MODEL=your-model MODEL_API_KEY=... \
  A2A_BEARER_TOKENS=dev-token PUBLIC_URL=http://127.0.0.1:8080/ adam-agent
```

The card is at `http://127.0.0.1:8080/.well-known/agent-card.json`. Every variable: [the environment reference](../reference/environment.md). Archives and signed checksums are on each [GitHub release](https://github.com/vymalo/another-adam-rs/releases); to verify one, see [Deploy and check a release](../how-to/releases/check-a-release.md#check-an-adam-agent-archive). The macOS binaries are not notarized.

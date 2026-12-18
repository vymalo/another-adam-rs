# The local stack: services, mocks and scripted models

`compose.yaml` starts the databases, WireMock stand-ins for the external systems and a local git remote. Under the `app` profile it also starts the coder and a general agent, wired to all of them. Ports bind to `127.0.0.1`; every credential is a dummy. To
run it: [Run it locally](../how-to/run-locally.md). End-to-end scripts: [Testing](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/how-to/testing.md#end-to-end-scenarios).

![The compose project: clients, the two app services, the mocks and the stores](dev-stack/stack.svg)

- Services: [stores and faults](dev-stack/stores.md), [mocks](dev-stack/mocks.md), [the coder and the agent](dev-stack/app.md)
- [Overrides](dev-stack/overrides.md)
- [`mock-openai` scenarios](dev-stack/mock-openai.md)
- [`mock-github-mcp`](dev-stack/mock-github-mcp.md)
- [Measuring a run's writes](dev-stack/measuring.md)

Other sections (`mock-github` scenarios, `mock-image-mcp`, `mock-uploads`, `git-server`, scripted models) are in
[the last full version](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/dev-stack.md).

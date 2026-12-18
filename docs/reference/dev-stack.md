# The local stack: services, mocks and scripted models

`compose.yaml` starts the databases, WireMock stand-ins for the external systems and a local git remote. Under the `app` profile it also starts the coder and a general agent, wired to all of them. Ports bind to `127.0.0.1`; every credential is a dummy. To
run it: [Run it locally](../how-to/run-locally.md). End-to-end scripts: Testing.

![The compose project: clients, the two app services, the mocks and the stores](dev-stack/stack.svg)

- Services: [stores and faults](dev-stack/stores.md), [mocks](dev-stack/mocks.md), [the coder and the agent](dev-stack/app.md)
- [Overrides](dev-stack/overrides.md)
- [`mock-openai` scenarios](dev-stack/mock-openai.md)
- [`mock-github-mcp`](dev-stack/mock-github-mcp.md)
- [Measuring a run's writes](dev-stack/measuring.md)

Other sections (`mock-github` scenarios, `mock-image-mcp`, `mock-uploads`, `git-server`, scripted models) are in

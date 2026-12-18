# Write an agent

An adam agent is **Markdown for what the model reads, Rust for what runs**. Most agents are only a folder that the
`adam-agent` binary serves, with no build. For tools of your own, add `#[tool]` functions and embed the folder in
your binary ([Embed adam](embed-adam.md)). The formats follow Claude Code and GitHub Copilot custom agents, Agent
Skills and `mcp.json`; the layout is [eve](https://eve.dev)'s.

* [The smallest agent](write-an-agent/the-smallest-agent.md)
* [What goes in the folder](write-an-agent/what-goes-in-the-folder.md)
* [Tools in Rust](write-an-agent/tools-in-rust.md)

| Read more | |
|---|---|
| Formats, validation, skills, subagents, MCP | [Agent files](../reference/agent-files.md) |
| What a binary does with a folder | [`bin/adam-agent`](../../bin/adam-agent/README.md) |
| Every variable | [Environment](../reference/environment.md) |
| The screen's tools | [`adam-ui`](../../crates/adam-ui/README.md) |
| Deploying a folder agent | [Deploy the coder](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/how-to/deploy-the-coder.md#a-folder-agent-instead-of-the-coder) |
| An AI assistant | the `adam-agent-folder` skill |

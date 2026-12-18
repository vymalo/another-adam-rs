# Decisions: the coder

Workspaces, repositories and the coder agent. The text of each ADR is private to the maintainers; see the [index](../09-architecture-decisions.md).

| ADR | Title |
|---|---|
| 0008 | A run's workspace holds several repositories and scratch projects |
| 0009 | GitHub per installation: an App or a token, and GitHub read through MCP |
| 0011 | A tool call's step carries its input and output, cut and redacted |
| 0013 | The coder has `run` (a command that keeps its changes) and `edit_file`; scratch work that shared a result completes without a pull request |
| 0017 | A GitHub App works on every account it is installed on that the deployment allows |
| 0018 | Extra MCP servers are a file merged over the agent's own, and a server may be optional |
| 0021 | The coder is Adam, a general agent that can code |
| 0026 | A failure the base has too is not the run's |
| 0038 | The coder drops OpenCode, and adam-acp stays a library |
| 0047 | adam-rs can be embedded in an application |
| 0072 | The coder verifies who the person is and asks GitHub before it touches a repository |
| 0091 | The coder knows six more languages: the files every repository has, and C and C++ |

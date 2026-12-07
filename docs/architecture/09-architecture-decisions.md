# Architecture decisions

The decisions behind adam-rs are ADRs, one per decision. The maintainers keep them in their private context
repository. The bench's tests read the statements of ADR 0048 that they check from
[`bench/decision-0048.json`](../../bench/decision-0048.json).

This page lists each ADR by number and title. The text of each ADR up to 2026-12-03 is in this repository's history,
at commit `1b32453f`, in [`docs/decisions/`](https://github.com/vymalo/another-adam-rs/tree/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions).

| ADR | Title |
|---|---|
| 0001 | Library first: host roles in `adam-host` |
| 0002 | Workspace placement as a closed enum |
| 0003 | A new task continues the conversation of the task it references |
| 0004 | Agent folders are read at run time, at startup |
| 0005 | One binary serves any agent folder (`adam-agent`) |
| 0006 | A2UI and the vymalo extensions in adam-rs |
| 0007 | Progress as steps and streamed text |
| 0008 | A run's workspace holds several repositories and scratch projects |
| 0009 | GitHub per installation: an App or a token, and GitHub read through MCP |
| 0010 | A run works in its repository's devcontainer, on a rootless Podman service |
| 0011 | A tool call's step carries its input and output, cut and redacted |
| 0012 | A file is an A2A artifact with a `raw` part; the coder shares one with `share_file` |
| 0013 | The coder has `run` (a command that keeps its changes) and `edit_file`; scratch work that shared a result completes without a pull request |
| 0014 | A `turn_output` answer is the run's answer |
| 0015 | Tools the orchestrator reports, long calls, and mentioned agents |
| 0016 | A message sent to a working task is steered into it (`steer/v1`) |
| 0017 | A GitHub App works on every account it is installed on that the deployment allows |
| 0018 | Extra MCP servers are a file merged over the agent's own, and a server may be optional |
| 0019 | A run's processes in a pod of their own |
| 0020 | Reasoning is streamed beside the answer, kept nowhere by the agent, and sent back only when the provider requires it |
| 0021 | The coder is Adam, a general agent that can code |
| 0026 | A failure the base has too is not the run's |
| 0027 | Every tool has a title for its step |
| 0028 | The card says which build answers |
| 0029 | adam-rs has an operator |
| 0030 | The A2A server is complete: push notifications, ListTasks, the extended card and card signatures |
| 0031 | Swagger UI and the A2A REST binding |
| 0032 | The tokens of each model call, and a task's totals |
| 0033 | Files from an MCP result, or from a remote subagent, are shared files |
| 0034 | A turn that asks nothing completes, and a scratch project lives for the thread |
| 0035 | Questions carry a title, a description and typed options |
| 0036 | The coder keeps to the access tier the person picks |
| 0037 | Parallel subagent calls, and an editing worker for the coder |
| 0038 | The coder drops OpenCode, and adam-acp stays a library |
| 0039 | The agent loop takes OpenCode's structure, and agents get plugins |
| 0040 | A shared package cache at /cache |
| 0041 | A run pod sees only its own run |
| 0042 | Run pods reach the internet through an egress proxy |
| 0043 | The time a run's commands use in a sandbox is reported as usage |
| 0044 | Paged tools and a stable prompt prefix; a plan, skills, commands and project context are built in |
| 0045 | A subagent can run in the background as a session the parent and the person talk to again |
| 0046 | The operator lives in the platform repository |
| 0047 | adam-rs can be embedded in an application |
| 0048 | A benchmark harness for adam-coder and OpenCode |
| 0049 | The tool calls of a turn run at the same time |
| 0050 | Hooks around the agent loop, compiled first and programs second |
| 0051 | A NUL is stored as the replacement character |
| 0052 | No Podman: a repository's own environment is a run pod of its image |
| 0053 | SQLite, a store service, a database per agent and a static coder |
| 0054 | A child session can be configured, edited and deleted, within what its folder allows |
| 0055 | A run's state is a head and an append-only transcript |
| 0056 | A2UI v1.0 only, a hard cutover |
| 0057 | Time is jiff, with the bytes chrono wrote |
| 0058 | The model's credentials come from a provider, asked for each call |
| 0060 | Schedules are parked runs |
| 0061 | A step names its retry policy |
| 0062 | A race of steps records its winner |
| 0063 | A reasoning effort is one setting, per model, configurable end to end |
| 0064 | Model profiles: the output cap, the extra body and presets follow the model |
| 0065 | Resource governance: admission, pools and OS limits |
| 0066 | A first request is lean, and tools load in groups |
| 0067 | A model call through an injector names its run, holds no key, and a refusal parks the run |
| 0068 | adam signs its own history |
| 0069 | The interface language is a hint, and a hint is all it is |
| 0070 | A secret is replaced where it is a value, and the mark says what happened |
| 0071 | A remote sandbox is one more `Environment`, and the seam is the port plus a conformance kit |
| 0072 | The coder verifies who the person is and asks GitHub before it touches a repository |
| 0073 | A conversation keeps its repository slots |
| 0074 | A folder agent can sleep, and wait on a named queue |
| 0075 | Metrics and traces are off by default and say nothing about a person |
| 0076 | A run records the journal epoch it started on, and a worker steps only the epochs its code can replay |
| 0077 | A model call carries the prompt statement and the person's envelope |
| 0078 | An agent's SQLite store is replicated per commit, and a new machine resumes a run from the copies |
| 0079 | Docs for people and docs for agents live apart |
| 0080 | Helm 4 and Kubernetes 1.37, a hard cutover |
| 0081 | An agent keeps a self-improvement memory near it, and what holds becomes the deployment's memory |
| 0082 | The SQL adapters keep their rules in the database |
| 0083 | The activity route has a listener and tokens of its own |
| 0084 | Releases are cut by release-please, and production pins a version |
| 0085 | An agent keeps the network tier a message names: what each tier means on a run pod and on a laptop |
| 0086 | A run signs its model requests with a certificate |
| 0087 | Runs are exported as training records |
| 0088 | The context window follows the model, and the history budget is 200,000 tokens |
| 0089 | Every child is a session, and the one-shot subagent tool goes |
| 0090 | A tool result is bounded when it is made, and a command that succeeds can say only that |
| 0091 | The coder knows six more languages: the files every repository has, and C and C++ |
| 0092 | The database pool is the host's setting, and a transaction-mode pooler is supported |
| 0093 | The seam between L1 and L2 is four ports: memory, evidence, review and the pure rule between them |
| 0094 | The adapters are thin: every store operation is a database procedure, and writes are serialized in the database |
| 0095 | The stronger tests check every adapter against one model, and run on `main` and `fix/tests/*`, not on every pull request |
| 0096 | The promotion pass is a port: built in by default, and a delegate over A2A can judge it |
| 0097 | Adam speaks three model wires, the Responses API by default, and a switch of model or gateway says what it costs |
| 0098 | A model call has an urgency, and each provider declares which urgencies it can serve |
| 0099 | adam is configured by a file, the environment overrides it, and the environment carries the secrets |
| 0100 | Docs follow Diátaxis, plain language and a context budget |
| 0101 | Only `tokio::sync`: no lock, once-cell or channel of `std` anywhere |
| 0102 | One image per class of binary: a slim `agent` image for folder agents |
| 0103 | The A2A server serves a public API catalogue |
| 0113 | Every endpoint keeps its standard binding and gains the compact signed one; a first-party caller never sends JSON, and bytes travel as bytes |

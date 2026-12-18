# Where it sits

Below the coder and above [`adam-workspace`](../../adam-workspace/README.md), which it uses without the GitHub adapter
(now the crate `adam-code-host-github`): the GitHub code host and the App's credentials stay the coder's. It depends on `adam-llm-agent` and
`adam-runtime`, not on the `adam` facade, so it does not bring `adam-assembly` and its HTTP client. Unix only for
now: the commands run through a login shell and kill a process group (Windows is slice 8).

# Language servers

`file_diagnostics`, `find_definition` and `find_references` use a **language server**: a process like a command that keeps running, with a pipe on stdin. The coder holds one per run, slot, language and project root, **on this worker**. It speaks JSON-RPC with `Content-Length` frames.

* **Stopping.** The registry is `Commands::language_servers()`. The agent's step, the sweep, the janitor and `use_repository_environment` stop it where they stop a command that keeps running.
* **No record, no beat.** A run another worker takes up starts a server there (placement `shared`; `affinity` and `isolated` keep a run where it is). The first worker's server stops by itself when idle (`LANGUAGE_SERVER_IDLE_SECS`) or when its run is over.

Tools, limits and lifecycle: [The coder agent](../../reference/coder-agent.md).

# Language servers

`file_diagnostics`, `find_definition` and `find_references` use a **language server**: a process like a command that keeps running, with a pipe on stdin. The coder holds one per run, slot, language and project root, **on this worker**. It speaks JSON-RPC with `Content-Length` frames.

* **Stopping.** The registry is `Commands::language_servers()`, so the agent's step, the sweep, the janitor and `use_repository_environment` stop it where they stop a command that keeps running, with no new wiring.
* **No record, no beat.** A run another worker takes up starts a server there (placement `shared`; `affinity` and `isolated` keep a run where it is). The first worker's server stops by itself when idle (`LANGUAGE_SERVER_IDLE_SECS`) or when its run is over.

Tools, limits and lifecycle: [The coder agent](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/coder-agent.md#language-servers).

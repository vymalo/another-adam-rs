# Per-model profiles (2)

`MODEL_ALIASES_FILE` (ADR 0063, ADR 0064) declares, for each model a deployment can call, whether it takes a
reasoning setting, which levels it accepts, how they are sent, its output cap, its context window
(ADR 0088)
and the members merged into its requests only. The types live here; the file is read by the binary (`adam-service`'s `ModelConfig`), and nothing
in this crate touches the file system.

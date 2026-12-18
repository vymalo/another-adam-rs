# The store, the server and the limits (7)

| Variable | Meaning | Default |
|---|---|---|
| `COMMAND_MEMORY_MAX` | the memory one command may use: a number of bytes, or a size with `KB`, `MB`, `GB` (binary: `2GB` is 2 GiB); at least 64 MiB, anything else is exit 78. Over it, the operating system stops the command (a `MemoryMax` of a systemd scope, else `RLIMIT_AS`) and the tool says `stopped: memory limit 2 GB`; the run goes on | a quarter of the RAM, at most 8 GB |
| `COMMAND_CPU_MAX` | the CPU one command may use: cores (`2`, `1.5`) or millicores (`500m`), at least `100m`, anything else is exit 78. Enforced as a `CPUQuota` of a systemd scope; without one it is **not enforced** and `adam-coder` says so at start | half the cores, at least 1 |
| `MODEL_TOKENS_PER_MINUTE` | the model's tokens per minute, 1 to 100000000; anything else is exit 78. Charged to one bucket the whole process shares, an estimate of four characters a token plus `max_output_tokens`; unset or blank meters none | unset |
| `SESSION_MAX_OPEN` | the most sessions of one conversation open at once (ADR 0045), 1 to 100; the root agent's `limits.max_open_sessions` may lower it for that agent, never raise it; **every role reads it**: the card's `maxOpen` and the refusal of a person's start on a control plane, and the model's own session tools on a worker, enforce the same value, so set it (and the next two) **the same on every role** | `16` |

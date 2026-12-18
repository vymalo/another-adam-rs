# Deploy the coder: values for limits

Part of [deploy the coder](../deploy-the-coder.md). The chart README has every value.

| Value | Decision |
|---|---|
| `config.maxParallelToolCalls` | tool calls of one turn at once, 1 to 32 (unset: 10) |
| `config.maxProcesses`, `config.maxGitProcesses` | processes of a worker, 1 to 256 (unset: 4); git processes, 1 to 64 (unset: 2) |
| `config.commandMemoryMax`, `config.commandCpuMax` | per command: `2GB`, `500m` (unset: a quarter of RAM up to 8 GB, half the cores) |

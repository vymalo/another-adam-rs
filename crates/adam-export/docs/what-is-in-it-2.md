# What is in it (2)

| Item | Purpose |
|---|---|
| `record_of(&RunMeta, &Conversation, &ExportOptions) -> Record` | One run to one record. Pure. |
| `record_with(&RunMeta, &Conversation, Option<&RequestShape>, &ExportOptions) -> Record` | The same, with the prompt and tools the run recorded (`Conversation::request`, read from the store); they win over the current ones and the record says `recorded`. |
| `samples_of(&RunMeta, &Conversation, &[TurnRequest], &ExportOptions) -> Vec<Record>` | One record per assistant turn since the run's last compaction, oldest first: the request of that call and its answer last (*Per-turn samples*). Pure; applies no token budget. |
| `TurnRequest { turn, shape: RequestShape }` | The prompt and tools a run recorded for its calls from `turn` on (`Conversation::requests`, read from the store). |
| `Samples` | `Run` (the default: one record per run) or `Turn` (one per assistant turn). |
| `estimated_tokens(&Record) -> u64` | The characters of a record's messages and tools divided by four, rounded up: an estimate, adam's own rule (`adam-llm-agent`'s history estimate). |
| `turns_lost_to_compaction(&Conversation) -> u32` | The run's turns before its last compaction, which have no sample. |

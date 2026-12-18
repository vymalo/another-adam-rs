# adam-plugin: `HookSet` and hooked values

| Item | What |
|---|---|
| `HookSet` | the ordered plugins and limits. `Clone` shares the plugins, so one set given to every agent of an assembly (`adam_assembly::BoundDef::hooks`) runs the same plugins in each. `limits()`, `with_limits`. `message_received`, `before_tool`, `after_tool` run them under `catch_unwind` and stop at the first decision |
| `HookLimits` | the deadline of one hook (1 s) and the retries of a retryable failure (1) |
| `HookError` | plugin name, an `adam-error` class, a reason (never an argument or a tool's answer). `is_retryable` follows the class |
| `HookedCall`, `HookedText` | what a hook sees: the tool's name and arguments, and the text the model will read. Both rewritable |
| `HookedMessage`, `MessageFile` | what `message.received` sees: the text (rewritable) and files **by reference** (name, media type, size, SHA-256), never bytes |
| `HookedModelRequest`, `ModelCallKind`, `HookedCompaction` | what `model.request` and `compaction.before` see. `HookedModelRequest` has the public field `kind`, so a hand-built literal needs it |

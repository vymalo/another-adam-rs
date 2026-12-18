# The API (4)

| `HookLimits` | the deadline of one hook (1 s by default) and how many times a retryable failure is tried again (1) |
| `HookSet` | the ordered plugins and their limits (`Clone`: a clone shares the plugins, so one set given to every agent of an assembly, `adam_assembly::BoundDef::hooks`, runs the same plugins in each); `limits()` reads them and `with_limits` replaces them; `message_received`, `before_tool` and `after_tool` run them, `catch_unwind` each call, and stop at the first decision (at `before_tool`, the first `Deny` or `Stop`: an `Ask` lets the rest decide) |
| `HookedCall`, `HookedText` | what a hook sees: the tool's name and its arguments (rewritable), and the text the model will read (rewritable) |
| `HookedModelRequest`, `ModelCallKind`, `HookedCompaction` | what a `model.request` hook sees (the call's kind, temperature, output bound and metadata) and what a `compaction.before` hook sees (the `context` it may add to the summary request). `HookedModelRequest` gained the public field `kind` (2026-11-26), so a hand-built literal needs it |

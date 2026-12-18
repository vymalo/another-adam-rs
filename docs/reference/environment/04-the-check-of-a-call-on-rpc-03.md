# The check of a call on `/rpc` (3)

**`IDENTITY_MODE=stamp`** (ADR 0110). The agent accepts a call signed by a leaf whose record has kind `orchestrator`, whose input
carries `caller` (`sub`, `device`, `kind`) and `thread`, with `iat` at most 300 s old and 60 s ahead. The user is `caller.sub`: it
scopes tasks, memory and approvals. The person's envelope travels on to the model gateway unread.

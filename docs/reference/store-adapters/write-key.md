# The write key and deterministic ids

`RunUpdate` has a field `write_key: Option<WriteKey>`, the commit's idempotency key (ADR 0094 K1). A store keeps the key of
the run's last commit. When a commit names that key at `expected + 1`, it returns the recorded record instead of a
`Conflict`. **A store that destructures `RunUpdate`, and a hand-built literal, stop compiling:** name the field or use
`RunUpdate::new`. The testkit's two K1 cases prove it.

Creating a run with a deterministic id gives idempotent "fire once" semantics, for example one run per cron tick across all
replicas. A second message on a conversation that has an open run gets `ConversationBusy`: resume the open run instead.

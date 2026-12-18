# The API (2)

| Item | What it is |
|---|---|
| `HookExec::start(Config)` | starts the program in a private directory, says hello, and checks the answer: `Error::Spawn`, `Error::Hello`, `Error::Protocol`, `Error::Malformed` and `Error::Config` are the ways a start fails (a binary reports them as exit 78) |
| `Config` | what the deployment owns, passed as a value: the program and its arguments, the variables it adds to `SAFE_VARS` (a plain upper-case name, never `PATH` or `LD_*`), the agents it applies to (`applies_to`), its working directory (an empty private one by default), its `Points`, its deadline (2 s by default, at most 30 s) and its scrubber |
| `Points` | the deciding points (`DecidePoint`: `message.received`, `tool.before`, `tool.after`, `model.request`, `compaction.before`, `run.ending`) and the events it observes (an exact name, `ns.*` or `*`); a deciding point is an enum, so an observe-only event cannot be named in `decide` |
| `HookExec` | the `Plugin`: the six deciding methods, `observe` and `subscriptions`, each a request and its verdict |
| `Error` | carries an `adam-error` class: a broken start or a broken line is `Invalid`, a missed deadline or a dead program is `Transient`, an action is `Unsupported` |

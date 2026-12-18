# The crates it is built from

  its class. It also holds the host's own tool and hook: `save_note` keeps a line in the host's notes, and
  `AsksBeforeSaving` asks before every call of it; `main.rs` installs both (`EngineBuilder::tools`, `plugin`), and the
  chat prints an approval as `? Save the note "..."? (save_note)` to answer with `/approve` or `/deny [reason]`, then
  `[approved]` or `[refused]`.
* `adam-model-responses`, `secrecy` and tokio's `io-std` and `io-util` are **dev-dependencies**: the embedded check reads
  normal dependencies only, so the engine's tree still holds no HTTP client and no TLS stack.
* `--dir <path>` adds the local agent (ADR 0047 slice 7 part 2): the file and command tools over `path`, with the host's
  `/approve` and `/deny [reason]` answering the asks for writes and commands. Without it, the chat is the screen's
  tools only.

## The crates it is built from

The crate's dependencies are the crates an embedded agent needs, each with its server parts turned off, and it
re-exports them:

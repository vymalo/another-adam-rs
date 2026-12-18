# adam-session-link

The port a session sends a message to another session of the **same person** with (session
messaging, card C1). It is the seam the rest of the framework does not have: `child-sessions/v1` is
parent to its own children, `ask_agent` needs the orchestrator, and steer is person to run. A
message here goes from one session to another, across locations, and lands in the receiver's
committed inbox.

## Parts

- [The port](docs/the-port.md)
- [What is here](docs/what-is-here.md), [more](docs/what-is-here-2.md)
- [Rules this crate keeps, The testkit](docs/rules-this-crate-keeps.md)

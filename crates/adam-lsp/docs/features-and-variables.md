# Features and variables

None: the crate has no feature and reads no environment variable. The coder's `CoderSettings` carry the idle time, the
bound on servers and the kill wait; a caller passes them in a `server::Want`.

## Safety

A server is never trusted: what it sends is bounded, `workspace/applyEdit` is answered `applied: false`, and every
process of a server is killed by group and by the environment's own `kill` at each stop point. A *safe* server must leave the
slot as it found it; the comparison is the caller's, and a difference stops the server. The crate forbids `unsafe` (the
kills go through the shell's `kill`) and takes no `std::sync` lock (ADR 0101).

## Tests

Unit tests sit beside the code: `ask` (limits, argument checks, project root, locations), `position`, `rpc` (framing and
bounds), `server` (the registry, with the stand-in servers of its own test module) and `table`. The tests that drive a whole
server through the coder's tools, with the scripted server `adam-lsp-script`, stay in
`crates/adam-coder/tests/language_servers.rs`: they need the coder's fixture, and a binary is only reachable from the tests
of the package that builds it.

```sh
cargo nextest run -p adam-lsp --locked
```

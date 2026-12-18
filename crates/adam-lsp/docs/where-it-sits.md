# Where it sits

It moved out of [`adam-coder`](../../adam-coder/README.md) so the client builds and tests on its own. **The three tools the
model sees stay in the coder**: `file_diagnostics`, `find_definition` and `find_references` are declared in
`adam_coder::tools::lsp`, with their names, schemas and descriptions, and call this crate. The coder re-exports the modules
(`adam_coder::tools::lsp::{position, rpc, server, table}`), so a path that named them still works.

## Where it sits

Above [`adam-code-tools`](../../adam-code-tools/README.md) and [`adam-workspace`](../../adam-workspace/README.md), below the coder.
It takes from `adam-code-tools` the shell a server runs in (`shell::shell_spec`), the process pool's seats
(`shell::seat_of`, `spawn_seated`), the process-group kills (`shell::kill_group`, `kill_group_blocking`, `kill_leftovers`), the
confined read of a file (`confine::open_for_read`) and the `Redactor`. It does not depend on `adam-coder`: what a caller must
compare after a call (the state of a slot, for a *safe* server) is a value of the caller's own type that the server keeps as
`dyn Any` (`Gate::remember_reference`, `Gate::reference`).

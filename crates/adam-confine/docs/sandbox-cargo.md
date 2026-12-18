# The sandbox and cargo

`~/.cargo/config.toml` is read-only here. The sandbox sets environment overrides **only** where the
applying configuration would break: a `target-dir` outside the project becomes `<project>/target`; an
`sccache`/`cachepot` wrapper is switched off; a linker at a hidden path becomes `cc`; with the network off
`CARGO_NET_OFFLINE=true`. A variable the host set is never replaced. Not covered: `include` files, `[source]`
replacements naming a hidden folder, `http.cainfo` at a hidden path, `cfg(...)` tables.
`network_off_note(output)` words a failed download for the model.

A command already nicer than 10 still starts (the larger niceness wins). Only temporary-root directories
holding the sandbox's marker are removed.

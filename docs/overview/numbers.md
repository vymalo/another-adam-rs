# The numbers, and how they were counted

![adam-rs by the numbers: 2 binaries, 2 container images, 3 host roles, 1 file to start an agent.](../public/brand/strip-light.svg)

They are read from the repository, so they can drift. Count again with these commands.

- **67 crates:** `ls crates | wc -l`. The two binaries are in `bin/` and not counted.
- **3 durable stores:** the `adam-store-*` crates, less `adam-store-testkit` (PostgreSQL, MongoDB, SQLite).
- **2 binaries:** `ls bin | wc -l` (`adam-agent`, `adam-egress`).
- **2 container images:** `agent` and `coder`, in [what is in the box](whats-in-the-box.md).
- **3 host roles:** the `Role` enum of [`adam-host`](../../crates/adam-host/README.md) (`all`, `control-plane`, `worker`).
- **1 file to start an agent:** `agent/instructions.md` ([the smallest agent](../how-to/write-an-agent.md#the-smallest-agent)).
- **Rust 1.98:** `rust-version` in the root `Cargo.toml`.

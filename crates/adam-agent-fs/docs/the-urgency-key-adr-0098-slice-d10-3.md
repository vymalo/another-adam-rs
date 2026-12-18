# The `urgency:` key (ADR 0098, slice D10) (3)

*Verified 2026-09-29* with cargo 1.94.1 (a scratch build script): `cargo::error=` and `cargo::warning=`
lines show as `error: pkg@version: text` and `warning: ...`, and a script that logged an error fails
the build (`error: build script logged errors`) even if it exits 0; a `rerun-if-changed` path that
does not exist makes the package dirty on every build (`the file ... is missing`); and creating a file
in a watched directory makes the package dirty. `cargo::error` needs cargo 1.84 or newer.

It writes `OUT_DIR/adam_agent.rs` (the source `include_agent!` includes) and
`OUT_DIR/adam_manifest.json` (the normalised manifest and the digest of each agent, for people and
tools), each only when the bytes changed, so an unchanged agent does not rebuild the crate.

# Embed adam: steps

Part of [embed adam](../embed-adam.md).

1. **Pin by full commit.** The crates are git dependencies on one 40-hex sha, never a branch or tag, all bumped
   together. Two revs mean two copies of the same traits and errors that name types that look equal.

   ```toml
   adam-host = { git = "https://github.com/vymalo/another-adam-rs", rev = "<40-hex sha>", default-features = false, features = ["supervisor"] }
   adam-runtime = { git = "https://github.com/vymalo/another-adam-rs", rev = "<same sha>" }
   ```

2. **TLS is built in.** `adam-store-postgres` and `adam-notify-postgres` use `rustls` on `aws-lc-rs`; `DATABASE_URL`
   picks the mode (`sslmode`, `sslrootcert`, `sslcert`, `sslkey`). There are no TLS Cargo features (ADR 0053): remove
   `tls-rustls` or `tls-native-tls`.
3. **Configuration is the host's.** `adam-host` never reads the environment. With `adam-service` the variables are
   [these](../../reference/environment/01-the-store-the-server-and-the-limits-01.md#both-binaries-adam-service).
4. **Map a failed `serve` to an exit code** with `adam_service::exit_code`: 78 configuration, 69 dependency down,
   71 OS, 70 internal.
5. **Leave `dev` and `mcp` off** unless you need them: a release must not watch files or start MCP processes.

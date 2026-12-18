# Reading through a lookup

* `adam-runtime` names nothing. It records its measurements under `labels::RunState` and links no HTTP client
  and no TLS stack, which keeps `adam-engine`'s embedded set clean (`cargo xtask check embedded-deps`, ADR 0047).
* `adam-egress` and `adam-git-sandbox` take `sdk`: they export, to a plain `http` collector, with no TLS
  provider.
* `adam-coder` and `adam-agent` take `aws-lc`, so they can export over `https`.

The integration test `tests/export.rs` needs `sdk`.

## Reading through a lookup

`Settings::from_lookup` and `init_with` read the two variables through a lookup (the configuration file under the
environment, ADR 0099); `from_env` and `init` are as before. A variable that is not UTF-8 is unset through a lookup.

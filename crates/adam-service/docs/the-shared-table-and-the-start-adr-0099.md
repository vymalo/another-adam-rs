# The shared table and the start (ADR 0099)

A binary starts `Signing` once, gives it to the model client (`ModelConfig::with_signing`) and to `Agents::signing`, so the
client and the readiness route follow the same holder. `ModelConfig::client` for `MODEL_AUTH=leaf` without it is an error
(`HttpConfigError::NoLeaf`). The `CallVerifier` port of an incoming call comes with `/rpc` and is not here. Tests:
`tests/leaf_signing.rs`.

## The shared table and the start (ADR 0099)

`adam_service::KEYS` is the table of the rows both agents read (a `&[adam_config::Key]`); `settings::take_config_flag`, `load`,
`lookup` and `log_in_force` are the start of a binary: take `--config`, load the file under the environment, read the
parsers through the result (the deprecated aliases, `DEPRECATED_ALIASES`, stay environment only), and log the file and the
key names it gave. `logging::env_filter_from` reads `RUST_LOG` through a lookup. `ConfigErrors` converts into `ConfigError` (exit 78).

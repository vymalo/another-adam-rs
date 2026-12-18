# adam-service: the shared table and the start (ADR 0099)

`adam_service::KEYS` is the table of rows both agents read (a `&[adam_config::Key]`). The start of a binary:

- `settings::take_config_flag` takes `--config`; `load` loads the file under the environment; `lookup` reads the
  parsers through the result (the deprecated aliases, `DEPRECATED_ALIASES`, stay environment only);
  `log_in_force` logs the file and the key names it gave.
- `logging::env_filter_from` reads `RUST_LOG` through a lookup.
- `ConfigErrors` converts into `ConfigError` (exit 78).

## `config_cmd` (slice C3)

The `config` command both binaries share. `parse` takes the arguments after `--config` is taken off. `run` answers on
the writers it is given and returns the exit code.

- `config print [--sources]`: the configuration in force, every secret as `<redacted>`.
- `config print --emit-file [PATH]`: a file with `${VAR}` references for the environment, written to `PATH` (which
  must not exist) or standard output.
- `config check`: loads the file, runs the binary's own parser over the result, lists every problem, and exits 78 or 0.

A wrong command line is 64. None of it starts a logger, listener or connection.

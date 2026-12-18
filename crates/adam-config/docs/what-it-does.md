# What it does

| Step | Rule |
|---|---|
| Which file | `Loader::config_flag` (`--config`), else `ADAM_CONFIG`, else `/etc/adam/adam.yaml`. Asked for and missing is an error; the default path missing is no file. `ADAM_CONFIG` set and blank turns the default off. Never the working directory |
| Read | at most 1 MiB, UTF-8, extension `.yaml`, `.yml` or `.json` (any other is an error) |
| Parse | YAML 1.2 (`no` is a string) or JSON, into the same value. Aliases are bounded (an alias bomb is refused), merge keys, unknown tags and duplicate keys are refused |
| Keys | dotted snake_case (`model.base_url`), nested or as a dotted name. A key not in the table is an error naming the closest; a value of the wrong kind is an error |
| References | `${VAR}` (unset or blank is an error), `${VAR:-default}`, `${file:/abs/path}` (at most 64 KiB, UTF-8, trailing newlines removed, empty is an error), `$${` is a literal `${`. Any other `${` is an error. A substituted value is never scanned again |
| Secret keys | `Key::secret()` must hold a reference and no default; a literal is an error naming the key, never the value. `Key::url_password()` lets a URL with no password be literal |

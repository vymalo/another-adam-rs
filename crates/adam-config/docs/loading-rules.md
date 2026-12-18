# Loading rules

| Step | Rule |
|---|---|
| File | `--config` (`Loader::config_flag`), else `ADAM_CONFIG`, else `/etc/adam/adam.yaml`. Asked for and missing: error; the default missing: none. A blank `ADAM_CONFIG` turns the default off. Never the working directory |
| Read | at most 1 MiB, UTF-8, `.yaml`, `.yml` or `.json`; YAML 1.2 (`no` is a string). Alias bombs, merge keys, unknown tags, duplicate keys refused |
| Keys | dotted snake_case (`model.base_url`). An unknown key is an error naming the closest |
| References | `${VAR}` (unset or blank: error), `${VAR:-default}`, `${file:/abs/path}` (64 KiB, trailing newlines removed, empty is an error), `$${` is a literal. A value is never scanned again |
| Secrets | `Key::secret()` must hold a reference, no default; a literal is an error naming the key, never the value |
| Layers | default, then file, then environment (`Key::var`). A blank variable never hides the file's value unless `allow_empty()` |

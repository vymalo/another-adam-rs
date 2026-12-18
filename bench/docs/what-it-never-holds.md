# What the bench never holds

Part of the [bench guide](../README.md).

The endpoint URL, the model id, the prices and the key are the owner's and live **outside** this repository.

**Files.** The harness refuses any file it reads or writes (the configuration, `$BENCH_HOME`, `--ledger`, `--out`) that is inside a work tree. It walks up from the real location of the path, with symlinks resolved and missing directories skipped. It refuses at the first directory with a `.git`, a directory or a file. It also refuses inside its own checkout and the working directory.

**Fields.** It refuses an unknown field, and a field **named like a secret** (`key`, `token`, `password`, `auth`, ...) that holds any non-empty value of any type. Only a number under a name that also says what it counts (`token_budget`) passes. It refuses a string with a known key prefix or long hex anywhere. The "long dense text" rule skips `modelId`, `modelLabel` and anything inside an arm, so a real id such as `Qwen3-Coder-480B-A35B-Instruct-FP8` is accepted.

**The key.** It is read only from the environment variable the configuration names. A key with a space, a line break or another control character is refused (exit 78, naming the variable, never the value).

**Endpoint.** An `http:` endpoint must be on the loopback (`127.x`, `localhost`, `::1`); any other host must be `https:`.

An error names the field and never quotes a value; the exit code is 78. The report shows the model's label, never its id, unless `--show-model-id`. These key tests are heuristics, not a guarantee: keep the key out of the file.

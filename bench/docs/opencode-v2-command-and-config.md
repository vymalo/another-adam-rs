# The bench: OpenCode V2 command and configuration

Part of [OpenCode V2](opencode-v2.md). Checked at 2.3.0, 2026-11-17, in the stub's journal unless noted.

| Fact | At 2.3.0 | Differs from 1.19.x |
|---|---|---|
| headless command | `opencode run [flags] [message...]`, `--format default\|json`, `--model provider/model#variant`, `--auto`, `--title`; `--standalone` runs a private server instead of the background service | **no `--dir`**; **`--standalone` is new** |
| the statement | on stdin it reaches the model byte for byte | none |
| `instructions`, an agent's `prompt` | both in the schema; `instructions` files are sent as "Instructions from: <path>" system text ([delivery](the-shared-prompt-delivery.md)). **Not run** (source only) | none known |
| `OPENCODE_CONFIG_CONTENT` | read, with `OPENCODE_CONFIG`, `OPENCODE_CLI_CONFIG_CONTENT`, `OPENCODE_CONFIG_DIR`; a config with provider, model, `permission`, `steps` ran. `OPENCODE_DISABLE_AUTOUPDATE` and `OPENCODE_DISABLE_MODELS_FETCH` are in the binary; no request but the stub's | none |
| provider | `@ai-sdk/openai-compatible`; the model id reaches the request; `stream_options.include_usage` is set; the limit goes as **`max_completion_tokens`** (8192) | 1.19 sent `max_tokens`; the meter clamps both |
| `permission` | `external_directory: deny` refuses a write outside the directory; `question` accepts only an action | none |
| agent `steps` | in the schema. **Effect not run**: a bad value (`"x"`) was accepted, so the stub proves nothing about `steps`, `small_model`, `autoupdate` or `share` | none |

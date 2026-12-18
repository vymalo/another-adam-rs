# `#[tool]` (5)

Bad input from the model is not an error of the run: a JSON mismatch becomes a `ToolOutput::error`
(the text is "invalid arguments for get_weather: missing field city", with backticks around the names)
that the model reads and corrects.
The call still runs inside `LlmAgent`'s journaled `tool:CALL_ID` step, so the retry rules of the `Tool`
docs apply unchanged.

Options, `#[tool(..)]`:

| Option | Meaning |
|---|---|
| `name = "..."` | the tool's name; default the function's. Must match `^[a-z][a-z0-9_]{0,63}$` |
| `type = Name` | the generated struct; default the function's name in `UpperCamelCase`. It has the function's visibility |
| `strict` | unknown argument fields are refused (`deny_unknown_fields`, and `additionalProperties: false` in the schema) |
| `classify` | the error type is `adam::error::Classify` (`adam_error::Classify`): retryable classes become `ToolError::Transient` (or `Retryable` with the class, for a rate limit or a conflict), the others `Permanent` (`ToolError::from_classified`) |

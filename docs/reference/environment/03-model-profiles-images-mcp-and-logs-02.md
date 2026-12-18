# Model profiles, images, mcp servers and logs (2)

| Variable | Meaning | Default |
|---|---|---|
| `MODEL_ECHO_REASONING` | `reasoning_content` or `reasoning`: send earlier reasoning back under that name (DeepSeek thinking mode with tools needs it); `MODEL_WIRE=chat` only | unset |
| `MODEL_PROMPT_CACHE_KEY` | `off` or `conversation`: with `conversation` every request carries `prompt_cache_key`, the first 32 hex digits of the SHA-256 of the conversation id (never the id; an unsalted hash, so whoever can guess an id can confirm it, and it goes only to the model provider), so a gateway with a prompt cache routes the requests of one conversation together. A `MODEL_EXTRA_BODY` member of the same name wins. Off by default: that a gateway accepts the member is *unverified*; anything else: exit 78 | `off` |
| `DEFAULT_MODEL_CONTEXT_WINDOW` | the context window of the model `MODEL` names, in tokens (1 to 9007199254740991), **used only when that model's profile in `MODEL_ALIASES_FILE` names no `contextWindow`**: a profile's window wins, alias by alias (ADR 0088). Details follow the table. | unset: reports carry no window |

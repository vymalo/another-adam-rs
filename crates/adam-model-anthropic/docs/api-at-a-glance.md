# API at a glance

| Item | What |
|---|---|
| `AnthropicConfig` | `base_url` (with its version prefix: `https://api.anthropic.com/v1`, or a gateway's `https://gw.example.com/anthropic/v1`), `path` (`/messages`), `api_key: SecretString`, `auth: AuthStyle`, `version` (`anthropic-version`, `2023-06-01`), `timeout`, `extra_headers`; `AnthropicConfig::new(base_url, api_key)` |
| `AuthStyle` | `ApiKey` (`x-api-key`, the default) or `Bearer` (`Authorization: Bearer`, for a gateway that takes one) |
| `AnthropicClient::new(config)` | the client; `Debug` shows the gateway by scheme and host only, never a key, a path or a header value |
| `.with_credentials(DynCredentials)` | the headers of every call come from this provider instead of the key (ADR 0058); request signing (ADR 0086) is one. `anthropic-version` is a default header, so a provider leaves it alone |
| `.with_prompt_cache(Option<CacheTtl>)` | the `cache_control` breakpoints (`FiveMinutes`, the default, or `OneHour`); `None` writes none |
| `.with_tool_search(Option<ToolSearch>)` | send a tool search tool (`Regex` or `Bm25`) and defer the tools a run was given after its first call; off by default |

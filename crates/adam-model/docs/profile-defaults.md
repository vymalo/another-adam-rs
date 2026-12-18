# adam-model: profile defaults

`DEFAULT_MAX_OUTPUT_TOKENS` is 128,000, used when folder, preset and profile set none. The new public fields (`fallback`, `endpoint`, `context_window`, `additional_tools`, `temperature`) need `..Default::default()` in a literal.

`ModelRequest::reasoning_effort` comes from the run's `vymalo.reasoningEffort`, else the agent's default. A client sends it by the profile's `reasoningWire`, after (and over) the extra body. No profile or wire: nothing.

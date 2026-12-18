# API at a glance (2)

| `OpenAiCompatible::with_profiles(ModelProfiles)` | the deployment's per-model profiles (`MODEL_ALIASES_FILE`): `ModelClient::profile` answers them, a request's `reasoning_effort` goes out through the model's `reasoningWire`, after the extra body (*Reasoning effort*), and a profile's `contextWindow` is what `ModelClient::context_window` answers for its alias, over `with_context_window` (`adam_model::resolve_context_window`, ADR 0088) |
| `PROVIDER` | `"openai"`: what `ModelClient::provider` says for this client, whatever gateway is behind it |
| `ReasoningField` | `ReasoningContent` (`reasoning_content`) or `Reasoning` (`reasoning`): the member that carries reasoning when a client echoes it |
| `MaxTokensField` | `MaxTokens` (default) or `MaxCompletionTokens`, for models that want the newer field name |
| `ExtraRoots`, `OpenAiCompatible::with_extra_roots(&roots)` | `MODEL_CA_FILE` (ADR 0067 decision 9): `ExtraRoots::read(path)` or `from_pem(bytes)` reads a PEM bundle and checks it with the TLS backend (a file that cannot be read, is not PEM, holds no certificate or one the backend refuses is `InvalidCaFile`); `with_extra_roots` builds the client again trusting them **beside** the default roots, for the model endpoint only. `Debug` says how many |

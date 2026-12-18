# What goes on the wire

```rust
use std::sync::Arc;
use adam_model::DynModel;
use adam_model_anthropic::{AnthropicClient, AnthropicConfig};
use secrecy::SecretString;

let model: DynModel = Arc::new(AnthropicClient::new(AnthropicConfig::new(
    "https://gateway.example.com/anthropic/v1",
    SecretString::from("key"),
))?);
```

## What goes on the wire

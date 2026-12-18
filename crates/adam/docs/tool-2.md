# `#[tool]` (2)

```rust
use std::sync::Arc;

use adam::model::MockModel;
use adam::prelude::*;

/// Shared state: any `Send + Sync + 'static` type the agent is given.
struct Units(&'static str);

/// Get the current weather for a city. Say which city; the answer is
/// in the agent's configured units.
#[tool]
pub async fn get_weather(
    units: State<Units>,
    /// The city, for example "Berlin"
    city: String,
    /// Days of forecast to include (default 0)
    #[serde(default)]
    days: u32,
) -> Result<String, ToolError> {
    if city.trim().is_empty() {
        return Err(ToolError::Permanent("city is empty".into()));
    }
    Ok(format!("{city}: 18 degrees {} (+{days} days)", units.0))
}

// The spec is what the model sees: name from the function, description from its doc comment,
// property descriptions from the parameter docs, `required` from the types.
let spec = GetWeather.spec();
assert_eq!(spec.name, "get_weather");
assert_eq!(
    spec.description,
    "Get the current weather for a city. Say which city; the answer is in the agent's configured units."
);
assert_eq!(spec.parameters["required"], serde_json::json!(["city"]));
assert_eq!(spec.parameters["properties"]["city"]["description"], "The city, for example \"Berlin\"");

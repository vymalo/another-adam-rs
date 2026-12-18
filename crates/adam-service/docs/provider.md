# adam-service: peak hours and provider

## `MODEL_PEAK_HOURS` (ADR 0098 D8)

`model.peak_hours`, unset by default, for example `Mon-Fri 01:00-04:00,06:00-10:00 UTC`. It becomes
`ModelConfig::peak_hours` (a new public field: literals break), parsed by `adam_model::PeakHours::parse`. UTC only, no
holiday calendar, nothing built in. Any other form is a startup problem (exit 78).

`ModelConfig::client` then wraps the client of any wire in `adam_model::OffPeakClient`, which declares
`Mechanism::OffPeak`. The hours attach to the one gateway the deployment configures. Unset, nothing is declared.

## `MODEL_PROVIDER` (ADR 0098 D6)

`model.provider`: `deepinfra`, `openrouter` or `together`; unset by default. It becomes `ModelConfig::provider` (a new
public field). Set, `ModelConfig::client` wraps the client of any wire in `adam_model::ProviderClient`, inside the
off-peak wrapper, so `serves` lists no more than the provider offers.

Startup problems (exit 78, naming `MODEL_PROVIDER`):

- a wire the provider is not declared to speak. DeepInfra with `MODEL_WIRE=responses`, which is also the default wire:
  set `MODEL_WIRE=chat`;
- `MODEL_BATCH`, `MODEL_BACKGROUND_WINDOW` or `MODEL_SERVICE_TIER` for a mechanism the provider does not offer in the
  shape the client sends. OpenRouter's and Together's batch are their own APIs, background mode is none of the three's,
  and only DeepInfra has a tier, only `flex`;
- any other word.

Tables and sources: `adam-model`'s `provider.rs`. Test:
`the_provider_setting_holds_the_client_to_what_the_provider_offers` in `config/tests/urgency.rs`.

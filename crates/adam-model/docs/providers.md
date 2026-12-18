# adam-model: peak hours and provider offers

## Peak hours (ADR 0098, slice D8)

`PeakHours` is the deployment's weekly UTC peak window, parsed from text like `Mon-Fri 01:00-04:00 UTC`. `OffPeakClient::new(inner, hours)` adds `Mechanism::OffPeak` (`MechanismSupport::peak_hours`). Grammar, rules and tests: [the agent page](../../../.agents/docs/reference/peak-hours.md).

## Provider offers (slice D6)

`Provider`, `ProviderOffers`, `Offer`, `ProviderClient`, `DEEPINFRA`, `OPENROUTER`, `TOGETHER` describe what a provider offers **as data** (`src/provider.rs`). Each row gives:

- mechanism, wires, `Api::Compatible` or the provider's `Api::Own`, models covered;
- window, caps, retention;
- source page and the day it was read (*verified 2026-12-03*), plus what is `not_declared`.

`ProviderOffers::restrict(serves, wire, model)` intersects the table with a client's `serves`. `ProviderClient::new(inner, provider)` applies it, so a wire the provider lacks serves nothing and `resolve` refuses it (DeepInfra on `/v1/responses`). A model is a row, never a branch (`TOGETHER_BATCH_MODELS`).

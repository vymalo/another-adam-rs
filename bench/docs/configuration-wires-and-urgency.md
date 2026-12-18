# Configuration: wires and urgency

Part of [configuration](configuration.md). Optional fields; the example is made up.

| Field | Meaning |
|---|---|
| `wire` | the wire adam speaks to the meter, and the meter to the endpoint (ADR 0097): `chat`, `responses` or `anthropic`; default `responses`. Set as adam's `MODEL_WIRE` for every run. OpenCode speaks `chat` whatever this says, so its calls are the `chat` row of the report |
| `wirePrices` | per wire, the prices that differ from `prices`: a wire may cache at its own price |
| `wirePaths` | per wire, the request path when it is not the endpoint's path plus the wire's (`/chat/completions`, `/responses`, `/messages`): a gateway serving Messages at `/anthropic/v1/messages` |
| `urgency` | what the endpoint serves (ADR 0098): `asked` is `interactive`, `deferred` or `bulk`; `mechanism` is `stream`, `background`, `tier`, `off_peak` or `batch`. Default `interactive` and `stream`. A mechanism lazier than `asked` is refused |
| `mechanismPrices` | per mechanism, `{ "multiplier": 0.5 }` of `prices`, above 0 and at most 1 (the cap counts the base prices, so it stays an upper bound). `stream` is 1 unless given. A mechanism with no entry has an unknown cost in the report |

```json
{
  "urgency": { "asked": "bulk", "mechanism": "batch" },
  "mechanismPrices": { "batch": { "multiplier": 0.5 } },
  "wire": "anthropic",
  "wirePrices": { "anthropic": { "cachedInputPerMTok": 0.3, "cacheWritePerMTok": 3.75 } },
  "wirePaths": { "anthropic": "/anthropic/v1/messages" }
}
```

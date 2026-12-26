# adam-service: card extensions

- `Agents::access_tiers` (`access-tier/v1`) makes the backend read, check and say the tier of a message. `serve` lists
  the extension on the card with those tiers unless the card lists it already (the coder lists its own).
  `parse_access_tier` reads a `MAX_ACCESS_TIER`-style variable the same way for every binary. Keeping to the tier is
  the agent's: the coder's `TierSource`, or `adam_assembly::AccessTierSource` for a folder agent.
- `serve` lists `uploads/v1` on every card (no params). The largest inline upload is `limits.max_inline_upload_bytes`,
  else `UPLOADS_INLINE_MAX_BYTES` (`inline_upload_threshold`). A tool that holds a file reads it from there.
- `serve` lists `file-refs/v1` (no params) when `MODEL_WIRE` is `responses` or unset (`ServiceConfig::file_refs`): the
  Responses client names a file to the gateway by id, and `chat` and `anthropic` refuse one. The card builder then
  lists the file types after `text/plain` in `defaultInputModes`.
- `A2A_RESOURCES` (`a2a.resources`, **on by default**) and `A2A_RESOURCES_BEARER_TOKENS` (`ResourcesSettings`): `serve` serves
  `resources/v1` and lists it on the card (a role that runs the control plane) only when a token is named. Each must also
  be in `A2A_BEARER_TOKENS`, or the config is refused (exit 78). `Agents::resources` gives the source of the pools
  (`Admission::snapshot`, or `Engine::resources().usage()`), and `Agents::resources_of` takes the process's admission. `adam-agent` and
  the coder give theirs. A role that runs no workers has no pools and reports every pool with no ceiling.
- `A2A_MEMORY` (`a2a.memory`, off by default): `serve` serves `memory/v1` over `Agents::memory` and lists it on the card (a role
  that runs the control plane). It needs `PERSON_MODE`, or the config is refused (exit 78). `memory_catalog(agent, MemoryStores)`
  makes the catalog of a process's L1, L2 and evidence, and `None` when a part the deployment named is out of reach: then
  `serve` logs one error and lists nothing. The evidence must be the store the promotion pass was given.
- `A2A_SCHEDULES` (`a2a.schedules`, off by default), with `A2A_SCHEDULES_MAX_PER_CALLER`,
  `A2A_SCHEDULES_MIN_INTERVAL_SECS` and `A2A_SCHEDULES_MAX_PROMPT_BYTES` (`SchedulesSettings`): `serve` registers the
  agent's scheduler if the binary did not, serves `schedules/v1` on the backend and lists it on the card (a role that
  runs the control plane).

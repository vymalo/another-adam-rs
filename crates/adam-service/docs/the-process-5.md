# The process (5)

`Agents::access_tiers` (`access-tier/v1`) makes the backend read, check and say the tier of a message, and `serve` lists the extension on the
card with those tiers unless the card lists it already (the coder lists its own, the same tiers). `parse_access_tier` reads a `MAX_ACCESS_TIER`-style variable
the same way for every binary. The agent keeping to the tier is its own: the coder's `TierSource`, or `adam_assembly::AccessTierSource` for a folder agent.
`serve` lists `uploads/v1` on every card too (no params); the largest inline upload is `limits.max_inline_upload_bytes`, else `UPLOADS_INLINE_MAX_BYTES`
([`inline_upload_threshold`]), and a tool that holds a file reads it from there.
`serve` lists `file-refs/v1` (no params) when `MODEL_WIRE` is `responses` or unset (`ServiceConfig::file_refs`: the Responses client names a file to the gateway by id; `chat` and `anthropic` refuse one, so their card promises none), and the card builder then lists the file types after `text/plain` in `defaultInputModes`.

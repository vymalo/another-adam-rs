# adam-ui: catalogs and the card

- `Catalog`, `Claimed`, `Component`, `CatalogError`, `canonical_json`, `catalog_digest`: a catalog read and checked
  against the digest it claims. `validate(instance)` checks against a component's schema. The canonical form and the
  digest are in [the contract](https://github.com/vymalo/another-agentic-system/blob/66db4ee5c885c12f28367a4c623f9c97c38e0930/docs/api/ui-catalog-v2.md#2-digest-version-and-the-lock).
- `CatalogCache`, `MAX_CACHED_CATALOGS`: the catalogs this process holds, by digest. 8; the oldest is dropped.
- `card_extensions()`, `with_card_extensions(card)` add the card entries: A2UI v1.0 (`acceptsInlineCatalogs: true`),
  `ui-catalog/v2`, `thread-tools/v1`, `mentions/v1`, `questions/v1`, and `steer/v1`. `steer/v1` is the host's promise
  that a message sent to a running task is read and never lost; `adam-llm-agent` keeps it.
- `A2UI_VERSION` is `1.0`: the version surfaces are written for (every operation says it in `version`) and the
  `protocolVersion` a catalog must have.
- `comparable(text)` and `is_format_or_control(c)` (re-exported from `adam-a2a-runtime`, which marks typed lines with
  them): `text` as compared, lowercase, without whitespace or Unicode Cc and Cf characters (U+FEFF, the zero-width and
  bidirectional marks). *Verified 2026-10-11*, Python 3 `unicodedata`, Unicode 14.0, widened for later versions.

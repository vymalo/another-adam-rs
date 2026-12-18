# Configuration

adam reads an optional `a2a.catalog` key of its file (ADR 0099), or `A2A_CATALOG` (a JSON object), which wins over the file.
Every key is optional, `snake_case`; unknown keys are refused.

| Key | Type | Default | Description |
|---|---|---|---|
| `base_url` | URL | origin of `PUBLIC_URL` | public origin, `https://host[:port]`, no path, no credentials; makes each `/path` absolute |
| `apis` | list | the A2A endpoint, agent card as `service_desc` | at least one |
| `apis[].anchor` | URL or `/path` | none | the API's root; no query, no fragment; unique |
| `apis[].title` | text | none | 1 to 120 characters |
| `apis[].service_desc`, `service_doc`, `service_meta` | links | empty | targets of that relation |
| `apis[].status` | links | none | at least one |
| `catalogs` | URL or `/path` list | empty | other catalogues (RFC 9727 section 4.3) |
| `max_age_secs` | integer | 300 | `max-age`, 1 to 86400 |

A link is `{ href, type, title }`: `href` an absolute `http(s)` URL or a `/path` on `base_url`; `type` and `title` optional.

A refusal names the key, never the value (`a2a.catalog.apis[1].status[0].href: names an internal path, which a public
catalogue never lists`), and the process exits as for other configuration problems.

# 0103. The A2A server serves a public API catalogue

Status: **Accepted** (2026-12-01). The owner, 2026-12-01:

> *"all backends need a /.well-known/api-catalog endpoint. OpenBilling, FoundYa, another-* (SaaS and OSS), anything that can matter."*

## Answer

`adam-agent` and `adam-coder` answer `GET` and `HEAD /.well-known/api-catalog` with an
[RFC 9727](https://www.rfc-editor.org/rfc/rfc9727.html) catalogue, with no credential. The shape is in
[the reference](../reference/api-catalog.md).

| Decision | In one line |
|---|---|
| Route | Public for every method. The route answers `405` with `Allow: GET, HEAD` to the rest. Every other path keeps its credential |
| Document | A Linkset in JSON ([RFC 9264](https://www.rfc-editor.org/rfc/rfc9264.html) arrays), `application/linkset+json; profile="https://www.rfc-editor.org/info/rfc9727"`. One `item` for each API. Each API has `status` and `service-desc` or `service-doc`, and `service-meta` when set |
| Answer | A SHA-256 `ETag` with `304`, `Cache-Control: public, max-age=300`, `X-Content-Type-Options: nosniff`, and the `Link` header with `rel="api-catalog"` |
| Default | The A2A endpoint at the origin of `PUBLIC_URL`: `service-desc` is the agent card, `status` is `/healthz`. With the docs on, `service-doc` is `/docs` and `service-meta` is `/openapi.json` |
| Configuration | The optional key `a2a.catalog` (variable `A2A_CATALOG`, a JSON object) sets `base_url`, `apis`, `catalogs` and `max_age_secs` |
| Rules | The file is refused when a link has an `admin`, `internal`, `metrics`, `debug`, `pprof` or `actuator` path segment, credentials or a fragment, or an anchor has a query. The message names the key and never the value |

## Options

| Option | Why not |
|---|---|
| Require the key | A deployment without it would stop at the upgrade, for a document it did not ask for |
| Serve `/.well-known/agent-card.json` as the catalogue | The card describes one agent. The catalogue lists APIs and links to the card |
| Open the route to `GET` and `HEAD` only | The authentication layer would answer `401` to a `POST`, where RFC 9110 asks for `405` |

## Consequences

* A client finds the A2A endpoint, its card and its health route from the origin.
* The variable `A2A_CATALOG` is new. ADR 0099 gives each key a variable, so the key table and the schemas carry it.
* The default origin is the origin of `PUBLIC_URL`. A deployment reached at another origin sets `a2a.catalog.base_url`.
* A worker with no A2A front serves no catalogue.

## Confirmation

`crates/adam-a2a/tests/catalog.rs` holds the document, the headers, `HEAD`, `304`, `405`, each refusal, and that no
credential is needed while the A2A endpoint answers `401`.

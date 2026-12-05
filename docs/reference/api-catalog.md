# API catalogue reference

The A2A server serves a public API catalogue at `/.well-known/api-catalog`, as [RFC 9727](https://www.rfc-editor.org/rfc/rfc9727.html) defines it. A client finds the A2A endpoint, its agent card and its health route from the origin alone. The decision record is [ADR 0103](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0103-the-a2a-server-serves-a-public-api-catalogue.md).

## 🌐 The endpoint

| Item | Value |
|---|---|
| Path | `/.well-known/api-catalog`, at the root of the origin |
| Methods | `GET` and `HEAD`. Any other method gets `405` with `Allow: GET, HEAD` |
| Authentication | None. The route sits outside every token, signature and certificate check |
| `Content-Type` | `application/linkset+json; profile="https://www.rfc-editor.org/info/rfc9727"` |
| `Accept` | Ignored. The linkset is the only format |
| Status codes | `200`, `304` when `If-None-Match` names the current `ETag`, `405` |

## 📨 Response headers

| Header | Value | Why |
|---|---|---|
| `Content-Type` | See above | [RFC 9727](https://www.rfc-editor.org/rfc/rfc9727.html) section 4.2 |
| `Link` | `<{origin}/.well-known/api-catalog>; rel="api-catalog"` | RFC 9727 section 2 requires it on `HEAD`. The service sends it on `GET` too |
| `Cache-Control` | `public, max-age=300` | A catalogue changes with a release, not with a request. `max_age_secs` changes it, up to 86400 |
| `ETag` | A quoted SHA-256 prefix of the body | Replicas of one build answer with the same value |
| `Content-Length` | The body's length, on `GET` and on `HEAD` | A client can size the answer from `HEAD` |
| `X-Content-Type-Options` | `nosniff` | The body is data |

A `HEAD` answer has the headers of `GET` and no body. A `304` answer has the `Link`, `Cache-Control` and `ETag` headers and no body.

## 📄 The document

The body is a Linkset in JSON ([RFC 9264](https://www.rfc-editor.org/rfc/rfc9264.html)). It has one member, `linkset`, an array of link context objects.

| Context | `anchor` | Members |
|---|---|---|
| The catalogue itself (first) | `{origin}/.well-known/api-catalog` | `item`: one target per API, `href` is the API's anchor and `title` its name. `api-catalog`: other catalogues, when the configuration lists any |
| One for each API | The API's root URL, absolute | The relations below |

Every relation holds an array of link target objects, even for one target (RFC 9264 section 4.2.2). A target has `href` (required, absolute), `type` (a media type) and `title`. Each is left out when the configuration does not set it.

### Relations

| Relation | Required | Points to |
|---|---|---|
| `service-desc` | One of `service-desc` and `service-doc` | The machine-readable description of the API: an OpenAPI document |
| `service-doc` | One of `service-desc` and `service-doc` | The documentation a person reads |
| `status` | Yes | The API's health endpoint |
| `service-meta` | No | Other machine-readable metadata |
| `item`, `api-catalog` | No | Only in the catalogue's own context |

A link to a description is never invented: list a `service-desc` only when the document exists.

### Versions

A major version is its own API entry with its own anchor path (`/v1`, `/v2`). The version is in the path and in the `title`. The catalogue has no version member. A retired version leaves the catalogue in the release that retires it.

### Authentication

The catalogue says nothing about how to authenticate. A caller reads that from the API's documentation and from the `401` the API answers with. The catalogue is public: it lists links and never data.

### What it lists

The catalogue lists the APIs a caller reaches at this origin. It never lists an operator path. The load check refuses a link with a path segment named `admin`, `internal`, `metrics`, `debug`, `pprof` or `actuator`. It also refuses a link that carries credentials or a fragment. An anchor carries no query.

## ⚙️ Configuration

adam reads an optional `a2a.catalog` key of its file ([ADR 0099](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0099-adam-is-configured-by-a-file-and-the-environment-overrides-it-and-carries-the-secrets.md)). Its variable is `A2A_CATALOG`, a JSON object, which wins over the file like every other. The key is **optional**, and so is each key in it. Keys are `snake_case`, as in the rest of the file. Unknown keys are refused.

| Key | Type | Default | Description |
|---|---|---|---|
| `base_url` | URL | the origin of `PUBLIC_URL` | The public origin: `https://host[:port]`, no path, no credentials. It makes each `/path` below absolute |
| `apis` | list | the A2A endpoint, with the agent card as `service_desc` | The APIs, at least one |
| `apis[].anchor` | URL or `/path` | none | The API's root. No query, no fragment. Unique in the list |
| `apis[].title` | text | none | A name a person reads, 1 to 120 characters |
| `apis[].service_desc` | list of links | empty | `service-desc` targets |
| `apis[].service_doc` | list of links | empty | `service-doc` targets |
| `apis[].status` | list of links | none | `status` targets, at least one |
| `apis[].service_meta` | list of links | empty | `service-meta` targets |
| `catalogs` | list of URL or `/path` | empty | Other catalogues, the `api-catalog` relation (RFC 9727 section 4.3) |
| `max_age_secs` | whole number | 300 | `max-age` in seconds, 1 to 86400 |

A link is `{ href, type, title }`. `href` is an absolute `http(s)` URL or a `/path` on `base_url`. `type` and `title` are optional.

A refusal names the key and never the value: `a2a.catalog.apis[1].status[0].href: names an internal path, which a public catalogue never lists`. The process exits with the other configuration problems when the key breaks a rule.

## 🧪 Example

The configuration:

```yaml
a2a:
  public_url: https://agent.example.test/a2a
  catalog:
    base_url: https://agent.example.test
    apis:
      - anchor: /a2a
        title: Agent A2A
        service_desc:
          - { href: /.well-known/agent-card.json, type: application/json }
        service_doc:
          - { href: /docs, type: text/html }
        status:
          - { href: /healthz }
```

The answer to `GET /.well-known/api-catalog`:

```http
HTTP/1.1 200 OK
content-type: application/linkset+json; profile="https://www.rfc-editor.org/info/rfc9727"
link: <https://agent.example.test/.well-known/api-catalog>; rel="api-catalog"
cache-control: public, max-age=300
etag: "9f2c0c1d5a7e44b0a1d6c3e8f7b2a490"
x-content-type-options: nosniff

{"linkset":[
  {"anchor":"https://agent.example.test/.well-known/api-catalog",
   "item":[{"href":"https://agent.example.test/a2a","title":"Agent A2A"}]},
  {"anchor":"https://agent.example.test/a2a",
   "service-desc":[{"href":"https://agent.example.test/.well-known/agent-card.json","type":"application/json"}],
   "service-doc":[{"href":"https://agent.example.test/docs","type":"text/html"}],
   "status":[{"href":"https://agent.example.test/healthz"}]}
]}
```

## 📍 Where it is served

| Item | Value |
|---|---|
| Binaries | `adam-agent` and `adam-coder`, on the control plane's A2A listener. A worker with no A2A front serves no catalogue |
| Authentication | The authentication layer lets the path through for every method, and the route answers `405` to what it does not serve. Everything else on the listener still asks for a token |
| Code | `adam-a2a` (`catalog`, `ServerOptions::with_catalog`) writes the document and mounts the route. `adam-service` reads `a2a.catalog` and derives the default from the card |
| Tests | `crates/adam-a2a/tests/catalog.rs` (the document, the headers, `HEAD`, `304`, `405`, each refusal, no credential needed beside a closed A2A endpoint) |

The default lists the A2A endpoint with `service-desc` the agent card and `status` `/healthz`. While the docs are on (`A2A_DOCS`, which needs `A2A_STANDARD`), it adds `service-doc` Swagger UI and `service-meta` the OpenAPI document.

## ✅ What was checked

| Fact | Source | Status |
|---|---|---|
| `GET /.well-known/api-catalog` returns the catalogue. `HEAD` returns a `Link` header with the `api-catalog` relation | RFC 9727 section 2 | *Verified* 2026-12-01, https://www.rfc-editor.org/rfc/rfc9727.txt |
| The document MUST be `application/linkset+json`, and SHOULD carry the profile `https://www.rfc-editor.org/info/rfc9727` | RFC 9727 section 4.2 | *Verified* 2026-12-01, same source |
| `service-desc`, `service-doc`, `service-meta` and `status` are the relations of the RFC's example | RFC 9727 appendix A.1, defined in RFC 8631 | *Verified* 2026-12-01 in RFC 9727. RFC 8631 itself was not read |
| `linkset` is the only member of the top object. Every relation holds an array, even for one target. `anchor` SHOULD NOT be relative. A target MUST have `href` | RFC 9264 sections 4.2.1 to 4.2.3 | *Verified* 2026-12-01, https://www.rfc-editor.org/rfc/rfc9264.txt |
| The RFC 9727 example in section 5.1 writes the `api-catalog` member as a string. RFC 9264 requires an array | RFC 9727 section 5.1, RFC 9264 section 4.2.2 | *Verified* 2026-12-01. This service follows RFC 9264 |
| The RFC asks for no `Link` header on `GET`, no `Cache-Control` and no `ETag` | RFC 9727 | *Verified* 2026-12-01 by reading sections 2 to 5. They are this service's choice |

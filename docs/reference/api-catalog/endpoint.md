# The endpoint and its headers

| Item | Value |
|---|---|
| Path | `/.well-known/api-catalog`, at the root of the origin |
| Methods | `GET`, `HEAD`. Any other: `405` with `Allow: GET, HEAD` |
| Authentication | None: the route sits outside every token, signature and certificate check |
| `Accept` | Ignored; the linkset is the only format |
| Status codes | `200`; `304` when `If-None-Match` names the current `ETag`; `405` |

| Header | Value | Why |
|---|---|---|
| `Content-Type` | `application/linkset+json; profile="https://www.rfc-editor.org/info/rfc9727"` | RFC 9727 section 4.2 |
| `Link` | `<{origin}/.well-known/api-catalog>; rel="api-catalog"` | RFC 9727 section 2 requires it on `HEAD`; sent on `GET` too |
| `Cache-Control` | `public, max-age=300` | a catalogue changes with a release; `max_age_secs` changes it, up to 86400 |
| `ETag` | quoted SHA-256 prefix of the body | replicas of one build agree |
| `Content-Length` | the body's length, on `GET` and `HEAD` | a client can size the answer from `HEAD` |
| `X-Content-Type-Options` | `nosniff` | the body is data |

`HEAD` has the headers of `GET`, no body. `304` has `Link`, `Cache-Control`, `ETag`, no body.

# What was checked

All *verified* 2026-12-01 unless noted.

| Fact | Source |
|---|---|
| `GET` returns the catalogue; `HEAD` returns a `Link` header with `api-catalog` | RFC 9727 section 2, <https://www.rfc-editor.org/rfc/rfc9727.txt> |
| The document MUST be `application/linkset+json`, SHOULD carry the profile `https://www.rfc-editor.org/info/rfc9727` | RFC 9727 section 4.2 |
| `service-desc`, `service-doc`, `service-meta`, `status` are the relations of the RFC's example | RFC 9727 appendix A.1, defined in RFC 8631 (*not read*) |
| `linkset` is the only top member; every relation is an array; `anchor` SHOULD NOT be relative; a target MUST have `href` | RFC 9264 sections 4.2.1 to 4.2.3, <https://www.rfc-editor.org/rfc/rfc9264.txt> |
| RFC 9727 section 5.1's example writes `api-catalog` as a string; RFC 9264 requires an array. This service follows RFC 9264 | both RFCs |
| The RFC asks for no `Link` header on `GET`, no `Cache-Control`, no `ETag`: they are this service's choice | RFC 9727 sections 2 to 5 |

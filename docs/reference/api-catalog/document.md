# The document and its relations

The body is a Linkset in JSON ([RFC 9264](https://www.rfc-editor.org/rfc/rfc9264.html)) with one member, `linkset`, an array
of link context objects.

| Context | `anchor` | Members |
|---|---|---|
| The catalogue itself (first) | `{origin}/.well-known/api-catalog` | `item`: one target per API (`href` the API's anchor, `title` its name); `api-catalog`: other catalogues, when configured |
| One per API | the API's root URL, absolute | the relations below |

Every relation holds an array, even for one target (RFC 9264 section 4.2.2). A target has `href` (required, absolute),
`type` (media type) and `title`; the last two are left out when not set.

| Relation | Required | Points to |
|---|---|---|
| `service-desc` | one of `service-desc`, `service-doc` | the machine-readable description (an OpenAPI document). List one only when the document exists |
| `service-doc` | one of the two | documentation a person reads |
| `status` | yes | the API's health endpoint |
| `service-meta` | no | other machine-readable metadata |
| `item`, `api-catalog` | no | only in the catalogue's own context |

Versions, authentication and what it lists: [rules](rules.md).

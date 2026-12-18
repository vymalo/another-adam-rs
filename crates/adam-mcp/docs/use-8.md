# Use (8)

`FileUploads` has three required methods, so an implementer written against this crate (none exists outside this repository) must provide them |

`Connect`, `Spawn` and `ListTools` are `ErrorClass::Transient` (the server may be up later); every other variant is
`Invalid` (the same files and policy never succeed).

**Breaking change: `Error::BearerBinding { server, why }` is a new variant of the closed enum `Error`** (it is not
`#[non_exhaustive]`, on purpose: a new refusal must fail to compile where it is not handled). A `match` on `Error` with no
wildcard arm stops compiling and needs one more arm (class `Invalid`, like every refusal of the files and the policy);
`Classify` and `Display` need no change. The rest of the change is additive: `CallBearer`, `McpPolicy::bearer_per_call`,
and a hand-written `Debug` for `McpPolicy` (the derived one printed the same settings; the new one adds the bindings).
`adam-assembly` is unchanged: the policy passes through `connect_mcp`, and its `Error::Mcp` already carries any
`adam_mcp::Error` as a source.

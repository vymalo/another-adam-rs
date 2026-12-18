# Errors of `adam-assembly`

`Error` is a closed enum. File-related variants carry an `Origin { agent, file }`. All are
`ErrorClass::Invalid` except `Manifest` (keeps its source's class) and `Mcp` (keeps the MCP error's class in
`class`; a server that is down is transient). `Mcp` exists in every build, with an opaque `source`.
`bind` and `model` return the first problem found.

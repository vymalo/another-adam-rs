# The shape of the `/rpc` schema

- **Values** keep A2A's names (`messageId`, `contextId`, `TASK_STATE_*`, `ROLE_*`). Ids, role, state and request members
  are typed; open members ride as `Json` (`parts`, `artifacts`, `history`, `statusUpdate`, `artifactUpdate`, `metadata`, the
  card). Extensions ride inside unchanged. A list absent in A2A is empty in the schema.
- **Every input starts with** `caller` (`sub`, `device`, `kind`), `thread`, `iat` (seconds), optional `envelope` (`user`,
  `binding`) and `extensions`. See [who the user is](user.md).
- **Errors** keep the A2A message: not found `-32001`, conflict `-32002`/`-32004`, bad request, internal.
- **Client.** With feature `client`, `adam_a2a::rpc::client` is generated and `adam_a2a::signed` signs each call with the
  caller's leaf. `adam_a2a::rpc::convert` maps SDK values (`a2a-lf`) to the schema's.

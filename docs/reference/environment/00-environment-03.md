# Environment variables (3)

The roles that run workers (`all`, `worker`) read everything below except where a row says otherwise.
A `control-plane` reads only `ROLE`, `DATABASE_URL`, the `ADAM_DATABASE_*` settings, `NOTIFY_LOCAL_ONLY`, `A2A_BEARER_TOKENS`, `PUBLIC_URL`, `LISTEN_ADDR`,
`ADAM_AGENT_DIR`, the `SESSION_*` limits and the optional `A2A_PUSH_*`, `A2A_CARD_SIGNING_*`, `A2A_BINDINGS` and `A2A_DOCS`, and a chart may set the rest for every role.

### The store `DATABASE_URL` selects

`adam-service` chooses the adapter from the scheme (ADR 0053,
decision 3). Every adapter is built into the binaries; a library build can take only the one it
needs (`store-postgres`, `store-sqlite`, `store-mongodb` features of `adam-service`).

| `DATABASE_URL` | Store | Signals across processes | Roles |
|---|---|---|---|
| `postgres://…`, `postgresql://…` | `adam-store-postgres` | `LISTEN`/`NOTIFY` (`adam-notify-postgres`) | `all`, `control-plane`, `worker` |
| `mongodb://…`, `mongodb+srv://…` | `adam-store-mongodb`; the path is the database (`adam` when it names none) | none: workers poll | `all`, `control-plane`, `worker` |
| `sqlite://<path>` | `adam-store-sqlite`; one file, one process, WAL | in-process (`LocalNotifier`) | **`all` only** |
| anything else | — | — | exit 78, naming the scheme |

# Upgrade a deployment: what the database does

Part of [upgrade an adam deployment](../upgrade-an-adam-deployment.md).

Finished runs older than 90 days are deleted by default (`RUN_RETENTION_DAYS`; [environment](../../reference/environment.md)).
An upgrade does not change that: a run you want to keep needs the variable set to `off` first.

Every process runs the store's `migrate` at start, whatever its role: the first new pod migrates and the others find
nothing to do. A migration is idempotent and takes a lock, so replicas starting together are safe. It writes a
`schema_version` row and **only raises it**. If the store is unreachable the pod exits 69; a failed migration exits by
its error's class ([exit codes](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2/docs/reference/errors.md#exit-codes)).

| Store | Schema version today |
|---|---|
| PostgreSQL | 6 |
| MongoDB | 5 |
| SQLite | 1; a file stamped newer than the binary is refused |

**A rollback is not the reverse of an upgrade.** An older image leaves the schema where it is. It may start and still not read what the newer one wrote. A run committed under the contract release is readable only by a binary that knows it. Treat a rollback past a schema bump as unsafe. The backup is the way back (*unverified* beyond that case).
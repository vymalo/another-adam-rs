# SQLite store: errors

A driver error becomes `StoreError::Backend { class, source }`, with the `rusqlite::Error` as source.

| Driver error | Class |
|---|---|
| `SQLITE_BUSY`, `SQLITE_LOCKED`, interrupted, I/O failure, full disk, schema change | `Transient` |
| `SQLITE_CORRUPT`, `SQLITE_NOTADB`, a type mismatch, an undecodable column | `Corrupt` |
| `SQLITE_READONLY`, `SQLITE_CANTOPEN`, a permission error | `Invalid` |
| an unmapped constraint, a misuse, anything else | `Internal` |

The adapter's own refusals: `InvalidInput` (the lock, a newer schema, a bad prefix, a body index that is not its
position) and `Corrupt` (not a SQLite file, an unknown status, a negative version, a vanished row).

A unique violation on create is `AlreadyExists` or `ConversationBusy`. A foreign-key violation is `NotFound`.

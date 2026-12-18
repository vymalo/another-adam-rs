# Errors

A driver error becomes `StoreError::Backend { class, source }` with the `rusqlite::Error` as its
source:

| Driver error | Class |
|---|---|
| `SQLITE_BUSY`, `SQLITE_LOCKED`, an interrupted operation, an I/O failure, a full disk, a schema change | `Transient` |
| `SQLITE_CORRUPT`, `SQLITE_NOTADB`, a type mismatch, a column that cannot be decoded | `Corrupt` |
| `SQLITE_READONLY`, `SQLITE_CANTOPEN`, a permission error | `Invalid` |
| a constraint this adapter did not map, a misuse, anything else | `Internal` |

The adapter's own refusals are `InvalidInput` (the lock, a newer schema, a bad prefix, a body index
that is not its position) and `Corrupt` (a file that is not a SQLite database, an unknown status, a
negative version, a row that vanished). A unique violation on a create is `AlreadyExists` or
`ConversationBusy`; a foreign-key violation is `NotFound`.

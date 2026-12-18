# adam-postgres: adam's own SQLSTATEs

The store's database functions (ADR 0082 decision 4) refuse with SQLSTATEs of class `AD`, which PostgreSQL does not
use. None ends in `000`, which marks a category code. `AdamSqlState` is the one table, beside the mapping of
PostgreSQL's own codes in `classify`. `adam-store-postgres` builds each `StoreError` from it.

| SQLSTATE | `AdamSqlState` | Raised when | Class |
|---|---|---|---|
| `AD001` | `InvalidInput` | a body row's index is not its position, an append starts past the rows, a head has no body | `Invalid` |
| `AD002` | `NonDeterminism` | the journal holds another step at this sequence number; the recorded name is the error's `DETAIL` | `Corrupt` |
| `AD003` | `Corrupt` | stored data breaks an invariant (a collected body slot is still occupied) | `Corrupt` |
| `AD004` | `Conflict` | a live attempt wrote a different body row, after rows were written, so the commit rolls back | `Conflict` |

Each code maps to the `StoreError` variant of the same name. The enum is closed on purpose: a new code is a new
variant, and every `match` fails to compile until it says what the code means. An `AD` code this release does not
know is `Internal`.

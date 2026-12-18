# adam-postgres: errors

`StoreError::Backend { class, source }`, with the driver's error as the source.

| Driver error | Class |
|---|---|
| I/O, TLS, a closed connection, a pool wait timeout or closed pool | `Transient` |
| a database error with SQLSTATE class `08` or `53`, or `40001`, `40P01`, `57P01`, `57P02`, `57P03` | `Transient` |
| adam's own `AD001` to `AD004` | [their class](sqlstate.md) |
| any other database error (a rejected statement) | `Internal` |
| a value or column that cannot be decoded | `Corrupt` (chosen by the adapter at `try_get`) |
| a bad connection string, a missing certificate file | `Invalid` |

One change from the `sqlx` mapping: `sqlx`'s `Protocol` and `WorkerCrashed` were `Transient`. `tokio-postgres` has no
equivalent, so what is not a database error, a closed connection or an I/O or TLS failure is `Internal`.

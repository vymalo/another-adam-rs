# Tests

Facts about Windows here come from the Microsoft documentation of `NtCreateFile`, `FILE_OPEN_REPARSE_POINT`,
`GetFinalPathNameByHandleW` and the naming of files. They are *verified* by reading on 2026-12-13, not by a run.

## Tests

```sh
cargo test -p adam-beneath-root --locked
cargo check -p adam-beneath-root --target x86_64-pc-windows-gnu --tests --locked
```

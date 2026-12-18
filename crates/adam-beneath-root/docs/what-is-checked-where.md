# What is checked where

| Check | Runs on |
|---|---|
| `check_component`: the names above | every target (unit tests in `src/component.rs`) |
| The crate type-checks for Windows | CI, `cargo xtask check windows-check` (also through `adam-git-sandbox` and `adam-workspace`) |
| A plain subdirectory opens; a junction or a symlink is refused at the end and on the way; a directory swapped for a junction is refused; `..`, a drive, a stream and a device name are refused; a file and a missing name are not directories | a Windows runner only (tests in `src/windows.rs`, CI job `windows-test`) |
| A file is made and read back; create-new refuses a name that is there and a link in the way; a file name that leaves the directory is refused; a rename replaces an open file; a link is renamed and removed itself; a directory is made, listed and removed; two names of a file have one id; a volume's space is read; a file's allocation is at least what was written and a junction is measured itself; a path and its handle have one id | the same job. *Unverified* until it has run |

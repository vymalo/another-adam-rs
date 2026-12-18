# What `Dir::open_child(name)` does

1. `check_component(name)` refuses, before any call: empty, `.`, `..`, a separator, a colon (drive or stream),
   a control character, a wildcard, a trailing dot or space, over 255 UTF-16 units, and a DOS device name
   (`NUL`, `CON`, `COM1`..., with or without extension).
2. `NtCreateFile` relative to the held handle with `FILE_OPEN_REPARSE_POINT`. The kernel gets the name as it
   is: no Win32 parsing, no drive, no `..`.
3. A reparse point of any kind is `ReparsePoint`; a non-directory is `NotDirectory`.
4. The handle's final path must be exactly one component below the held directory's (`Outside`). A short name
   (`PROGRA~1`) passes.

`Dir::open_root(path)` follows links: the operator chose it. Handles use all three `FILE_SHARE_*` flags, so
holding one does not stop a run from replacing the directory.

The check ends when the open does: a command later given the path as text opens it again, and a swap between
is not seen (as on Unix). The check buys that the place was a plain directory of the volume a moment before.

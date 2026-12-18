# What an open does (2)

1. `check_component(name)`: one plain name. Refused before any call: empty, `.`, `..`, a separator, a colon (a drive, or a stream
   as in `name:stream`), a control character and a wildcard. Also refused: a trailing dot or space, and a name over 255 UTF-16 units.
   A DOS device name (`NUL`, `CON`, `COM1` ...) is refused too, with or without an extension.
2. `NtCreateFile` relative to the held handle, `FILE_OPEN`, `FILE_DIRECTORY_FILE | FILE_OPEN_REPARSE_POINT`. The kernel gets the
   name as it is: no Win32 path parsing, no drive, no `..`.
3. The attributes of the opened handle: a reparse point of any kind is refused (`ReparsePoint`), and so is anything that is not a
   directory (`NotDirectory`).
4. The final path of the handle (`GetFinalPathNameByHandleW`) must be exactly one component below the final path of the held
   directory (`Outside`). A short name (`PROGRA~1`) passes: it is the same entry in the same directory.

`Dir::open_root(path)` follows links in `path`: the operator chose it. Its final path is what children are checked against.

Handles are opened with `FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE`, so holding one does not stop a run from
replacing the directory.

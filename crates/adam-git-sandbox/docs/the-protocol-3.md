# The protocol (3)

A string is text when it is valid Unicode. On Unix, the rest crosses as the bytes the system holds, unchanged
(`{"b64": "..."}`). On Windows, a string is UTF-16 and has no such bytes, so the sandbox carries valid Unicode only:

* A Windows client with a string that holds an unpaired surrogate sends nothing and fails with
  `ProtocolError::NotUnicode` (class `Invalid`: the same input never works).
* A Windows server that reads a `b64` form whose bytes are not UTF-8 refuses the request as `bad_request`. A Unix client's
  non-UTF-8 argument therefore does not run on a Windows server. It is refused, never changed into another string.
* `GIT_SANDBOX_GIT` is an executable file. On Unix that is an execute bit; on Windows there is no mode, so it is a file named
  `*.exe` or `*.com`. A `.bat` or `.cmd` file is refused, because `cmd.exe` would read the arguments again as its own syntax.

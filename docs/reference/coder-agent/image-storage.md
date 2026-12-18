# Image storage

Bytes live at `<WORKSPACE_ROOT>/images/<scope>/<sha256>.<ext>` (`crates/adam-coder/src/images.rs`, `FileImages`).

- **Scope:** 32 hex digits of a SHA-256 of the conversation's id (the root run's id with none). So a later task still sees
  the first screenshot.
- **Files:** directories `0700`, files `0600` made with `O_EXCL`, no link followed. At most 64 MiB a scope, 4 MiB an image.
- **The hash is checked on the first read of a file in a process.** A command of the local environment runs as the same
  user and can rewrite a file, so the bytes are checked before use. They are then kept in memory for the process (64 MiB in all, oldest first). Later turns of the scope send them without a re-read. A file changed after that is not re-read,
  and the changed bytes are never sent. A file that cannot be read the first time is "could not be loaded".
- **Keeping an image replaces** a file it would refuse to load (a hard link or other bytes planted under its name). So a
  planted file cannot make an image unloadable for good.
- Two worker processes on one volume may each overshoot a scope's 64 MiB by one image. Check and write are serialised within a process only, as for kept output.

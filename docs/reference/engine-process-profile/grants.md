# Read grants

A read grant (the executable's directory and `EngineProfile::reading`) is a file, or a directory no other user can write. The directory is owned by root or the user, not world-writable and not sticky. It is not group-writable unless the group is the user's own private one (group id equal to user id).

It may not be:

- under `/tmp`, `/run` (except `/run/media`, where user volumes mount), `/var` (except `/var/cache/fontconfig`), `/mnt`,
  `/media`, `/srv` or `/opt`;
- under `/etc` (the listed files only), `/proc`, `/sys`, `/dev` or `/boot`;
- a person's home folder (`/home/<name>`), `/root`, or a folder that holds one: list the files.

**A grant inside a home folder is allowed** when it passes the owner and mode rule. Examples: the folder a developer runs the app from, a `~/.local` install. The ban is on the home folder itself.

**A grant on a read-only mounted filesystem is accepted wherever it is.** The exceptions are the system places (`/etc`, `/proc`,
`/sys`, `/dev`, `/boot`) and a home folder itself. Nobody can write it, so the owner and mode checks and the shared places
do not apply. That is how an AppImage's squashfs at `/tmp/.mount_XXXXXX` can be the executable's directory.

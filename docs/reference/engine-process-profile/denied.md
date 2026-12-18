# Denied

- **Files:** every other file (no `$HOME`, `/run/user`, `/tmp` itself, `/etc/passwd`). Any change of a file's metadata, by
  path or descriptor (`chmod`, `chown`, `utimes`, `futimens`, `setxattr`, `file_setattr`: Landlock governs none. And a
  read-only descriptor of a user's file is enough).
- **Network:** TCP (Landlock ABI 4: bind and connect; seccomp: no `AF_INET`, `AF_INET6`, `AF_NETLINK`, `AF_PACKET`).
  Every unix socket type but stream and seqpacket (`SOCK_RAW` is a datagram socket in the kernel). Abstract unix sockets
  and signals to another process (Landlock ABI 6 scopes).
- **Processes:** `fork`, `vfork`, `clone` without `CLONE_THREAD`, `execve`, `execveat`, `setsid`, `setpgid` (a content
  process makes threads only). The scheduling, priority and I/O class of any other process.
- **Watching and kernel:** `inotify`, `fanotify`, `ptrace`, `keyctl`, `add_key`, `mount`, `unshare`, `setns`, `bpf`,
  `perf_event_open`, `io_uring`, `userfaultfd`, `process_vm_*`, `open_by_handle_at`, `TIOCSTI`, `kexec`, SysV and POSIX
  IPC, and the other architecture's calls.
- **Unknown calls:** every system call number the filter does not know (a newer kernel's) gets `ENOSYS`. This holds until a table of what the engine calls replaces the deny list.

**No resource limit is set.** Not `RLIMIT_AS` (SpiderMonkey reserves address space) and never `RLIMIT_NPROC`.

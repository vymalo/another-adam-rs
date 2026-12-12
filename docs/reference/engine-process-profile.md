# The engine-process profile

`adam-confine` confines a **running process** for a host application's embedded browser engine: the host starts it, and
it confines itself first thing. The command sandbox of the local agent wraps a program the host starts; this does not.

```rust
use adam_confine::{EngineProfile, Sandbox};

// First thing in the engine process, before it makes a thread.
let profile = EngineProfile::new("/tmp/.tmpAb12/ipc").with_private_tmp("/tmp/engine-7f3a");
Sandbox::enter_current_process(&profile)?;
# Ok::<(), adam_workspace::ConfineError>(())
```

## What `enter_current_process` does

It applies `no_new_privs`, a Landlock ruleset (files, TCP, abstract sockets, signals) and a seccomp filter to the
calling process. There is no spawn, no work folder, no namespaces and no git guard.

* **Call it once, first thing, before the process makes a thread.** Landlock and seccomp bind the calling thread and the
  threads made after it, not the ones that exist. So it refuses a process with a second thread (it counts
  `/proc/self/task`) and a second call. (Landlock and seccomp can synchronise every thread on this kernel, but a thread
  that has run may hold descriptors and mappings the profile would have denied, so it is not used.) Descriptors already
  open stay usable: open nothing the engine should not keep.
* **Errors, always with nothing applied.** `ConfineError::Invalid`: the caller is at fault (a second thread, a second
  call, a path the profile refuses). `ConfineError::Unavailable`: the machine cannot do it (no Landlock or seccomp, an
  ABI below `with_min_landlock_abi`, a system call refused before any layer was on).
* **It does not return a half-confined process.** If seccomp fails after Landlock is on, the process aborts with a line
  on stderr: there is no error for a host to treat as a degraded mode.

## Allowed

Read and execute: `/usr`, `/lib*`, `/bin`, `/sbin`, `/etc/fonts`, `/etc/ld.so.cache`, `/etc/localtime`, the executable's
directory and the directories the host names (`EngineProfile::reading`, the `LD_LIBRARY_PATH` ones). Read:
`/var/cache/fontconfig`, `/proc/self`, `/proc/meminfo`, `/proc/cpuinfo`, `/proc/stat`, `/proc/sys`,
`/sys/devices/system/cpu`. Devices: `/dev/null`, `zero`, `full`, `random`, `urandom`. Read and write, and the right to
make a unix socket: the IPC directory (`EngineProfile::new`) and a private temporary directory (`with_private_tmp`).
Sockets: `AF_UNIX` of type `SOCK_STREAM` and `SOCK_SEQPACKET` only, `socketpair`, `sendmsg` and `recvmsg` with
`SCM_RIGHTS`; `memfd_create`, shared `mmap`, threads, `PROT_EXEC` mappings, `futex`, `epoll`, `eventfd`, `timerfd`,
`prctl`; `setpriority`, `ioprio_set`, `sched_set*` on the process itself.

A read grant (the executable's directory and `EngineProfile::reading`) is a file, or a directory that no other user
can write: owned by root or by the user, not world-writable, not sticky, and not group-writable unless the group is the
user's own private one (group id equal to user id). It may not be under `/tmp`, `/run` (except `/run/media`, where the
user's volumes are mounted), `/var` (except `/var/cache/fontconfig`), `/mnt`, `/media`, `/srv` or `/opt`, nor under
`/etc` (the listed files only), `/proc`, `/sys`, `/dev` or `/boot`, nor be a person's home folder (`/home/<name>`), `/root`
or a folder that holds one: list the files. **A grant inside a home folder is allowed** when it passes the owner and mode
invariant (the folder a developer runs the app from, a `~/.local` install): the ban is on the home folder itself. **A grant on a filesystem mounted read-only is accepted wherever it is**, except under the system places
(`/etc`, `/proc`, `/sys`, `/dev`, `/boot`) and a home folder itself: nobody can write it, so the owner and mode
checks and the shared places do not apply. That is how an AppImage's squashfs at `/tmp/.mount_XXXXXX` can be the
executable's directory. The IPC and temporary directories must be directories of the user's own that no one else can
write to, and not a place that holds more than the host meant to give.

**Descriptors.** Entering closes every descriptor above standard error except the ones the host lists
(`EngineProfile::keeping_descriptor`), so a descriptor made before the call keeps no power: an inotify descriptor, a
descriptor of a file outside the grants. **`close_range` closes descriptors that Rust objects may still own:** the host
lists every descriptor it means to keep, or forgets (`std::mem::forget`, `into_raw_fd`) the objects that own the others
before it enters. A debug build aborts with "IO Safety violation: owned file descriptor already closed" when one is
dropped later; a release build would close whatever descriptor has since reused that number.

## Denied

Every other file (no `$HOME`, no `/run/user`, no `/tmp` itself, no `/etc/passwd`); TCP (Landlock ABI 4: bind and connect;
seccomp: no `AF_INET`, `AF_INET6`, `AF_NETLINK`, `AF_PACKET`); abstract unix sockets and signals to another process
(Landlock ABI 6 scopes); every unix socket type but stream and seqpacket (`SOCK_RAW` is a datagram socket in the
kernel); any change of a file's metadata, by path or through a descriptor (`chmod`, `chown`, `utimes`, `futimens`,
`setxattr`, `file_setattr` and kin: Landlock governs none of them, and a read-only descriptor of a file the user owns is
enough); `inotify` and `fanotify`; every system call number the filter does not know (a newer kernel's), which gets
`ENOSYS` until a table of what the engine calls replaces the deny list; the scheduling, priority and I/O class of any other
process; `fork`, `vfork`, `clone` without `CLONE_THREAD`, `execve`, `execveat`, `setsid`, `setpgid` (a content process
makes threads only); `ptrace`, `keyctl`, `add_key`, `mount`, `unshare`, `setns`, `bpf`, `perf_event_open`, `io_uring`,
`userfaultfd`, `process_vm_*`, `open_by_handle_at`, `TIOCSTI`, `kexec`, SysV and POSIX IPC, and the other
architecture's calls.

**No resource limit is set.** Not `RLIMIT_AS` (SpiderMonkey reserves address space) and never `RLIMIT_NPROC`.

## Where it differs from the first spec

1. **There is no private `/tmp`.** Without a mount namespace it cannot be made. The host makes a `0700` directory, sets
   the engine's `TMPDIR` to it and names it; `/tmp` stays denied.
2. **`connect` to a unix path socket.** Landlock (ABI 8) does not govern it and seccomp cannot read the address, so with
   `AF_UNIX` allowed the engine could reach every path socket the user's permissions reach: the session bus, the
   keyring, `docker.sock`. `UnixConnect::Never` (the default) closes `connect`; the host passes a descriptor, or the
   engine `bind`s in the IPC directory and `accept`s. `UnixConnect::Anywhere` is for a channel that connects by name
   (`ipc-channel`, over `SOCK_SEQPACKET`). With it the probe says the profile alone leaves a hole, and **a mount
   namespace that mounts only the IPC directory closes it**: the host reports the engine isolated only with that layer
   on.
3. **More is denied than the spec said:** unix datagram and raw sockets, the path-based metadata calls, `inotify`, the
   other-process scheduling calls, `fork`/`exec`/`setsid`, SysV and POSIX IPC, a read path that is too broad.

## The probe

`Sandbox::probe_engine(&profile) -> EngineProbe` runs the real profile in a process of its own (`adam-sandbox-exec
--engine-check`, shipped beside the app like the command sandbox's) on a canary and reads what each layer did. It returns
data, not text: `layers_hold()`, `failed` (each with its `EngineLayer`, name and what it said), `landlock_abi`,
`path_connect_open`, `not_tried`. `EngineProbe::isolation(namespace_closes_path_connect)` is `Full` only when a file
outside the allowed paths cannot be opened, made or have its metadata changed, TCP cannot be bound or connected (on a
socket made before the profile, so Landlock's rule is seen apart from seccomp's), a descriptor passes over a unix socket
pair, an abstract socket and the host process cannot be reached, `ptrace`, `keyctl`, `unshare`, `fork`, `exec` and the
scheduling of another process are refused, and threads, executable mappings, the fonts and a socket in the private
temporary directory still work. A check that is not reported is a failure.

## Limits the host knows about (low, host contract)

* **A read grant is judged at its root.** The owner and mode invariant is checked on the grant itself, not on every
  entry below it, and "read-only filesystem" means a read-only *mount*: the same files can be writable through another
  mount, and a writable mount can sit inside a read-only grant (Landlock's rule covers the whole hierarchy). So another
  process that can write below a grant can feed the engine what it reads. A host that builds its own mounts keeps
  them read-only throughout; a host with a squashfs only (an AppImage) is covered.
* **What `close_range` cannot take back.** A shared writable mapping of an outside file made before entering stays
  writable, and descriptors 0, 1 and 2 keep their power (stderr redirected to a file can be written). "Open nothing
  before" includes mappings, and standard error should be a descriptor the engine may write.

## What stays outside the profile

These are contained by the host's mount, pid and network namespaces, not by Landlock or seccomp: an abstract socket name
can be bound (squatted) in the host's network namespace; `/proc/self/net/*` lists the host's sockets and connections;
`stat` of a path outside the grants says whether it exists; a descriptor the host leaves open keeps its power.

## Tests

`tests/engine.rs` runs each escape without the layer that stops it (it must work) and then with it, per layer
(`--no-landlock`, `--no-seccomp` of the `test-util` feature); checks that a failing layer makes the profile refuse and
a failing seccomp ends the process; and that `probe_engine` names the layer that is missing. A canary that waits for
anything ends itself after a minute. `ADAM_TEST_REQUIRE_SANDBOX=1` turns "this machine has no Landlock ABI 6 and
seccomp" from a skip into a failure.

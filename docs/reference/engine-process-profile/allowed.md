# Allowed

| Kind | What |
|---|---|
| Read and execute | `/usr`, `/lib*`, `/bin`, `/sbin`, `/etc/fonts`, `/etc/ld.so.cache`, `/etc/localtime`, the executable's directory, and directories the host names (`EngineProfile::reading`, the `LD_LIBRARY_PATH` ones) |
| Read | `/var/cache/fontconfig`, `/proc/self`, `/proc/meminfo`, `/proc/cpuinfo`, `/proc/stat`, `/proc/sys`, `/sys/devices/system/cpu` |
| Devices | `/dev/null`, `zero`, `full`, `random`, `urandom` |
| Read, write, make a unix socket | the IPC directory (`EngineProfile::new`) and a private temporary directory (`with_private_tmp`) |
| Sockets | `AF_UNIX` of type `SOCK_STREAM` and `SOCK_SEQPACKET` only; `socketpair`, `sendmsg` and `recvmsg` with `SCM_RIGHTS` |
| Other calls | `memfd_create`, shared `mmap`, threads, `PROT_EXEC` mappings, `futex`, `epoll`, `eventfd`, `timerfd`, `prctl`; `setpriority`, `ioprio_set`, `sched_set*` on the process itself |

The IPC and temporary directories must be the user's own, writable by no one else. And not a place that holds more than
the host meant to give. A read grant must pass [these rules](grants.md).

# The probe

`Sandbox::probe_engine(&profile) -> EngineProbe` runs the real profile in a process of its own on a canary and reads what each layer did. The process is `adam-sandbox-exec --engine-check`, shipped beside the app like the command sandbox's. It returns
data: `layers_hold()`, `failed` (each with its `EngineLayer`, name and message), `landlock_abi`, `path_connect_open`,
`not_tried`.

The probe works in an `engine-probe-…` folder of its own (`0700`), made in the folder that holds the IPC directory,
and removes it. It does not change that folder. The probe is `not_tried` when that folder is a link or another user's,
or when others can write to it and it is not sticky.

`EngineProbe::isolation(namespace_closes_path_connect)` is `Full` only when all hold:

- a file outside the allowed paths cannot be opened, made or have its metadata changed;
- TCP cannot be bound or connected (on a socket made before the profile, so Landlock's rule is seen apart from seccomp's);
- a descriptor passes over a unix socket pair;
- an abstract socket and the host process cannot be reached;
- `ptrace`, `keyctl`, `unshare`, `fork`, `exec` and another process's scheduling are refused;
- threads, executable mappings, the fonts and a socket in the private temporary directory still work.

A check that is not reported is a failure.

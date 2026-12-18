# The engine-process profile (2)

`Sandbox::enter_current_process(&EngineProfile)` (Linux, x86-64 and aarch64) confines **the calling process**: a host
application's embedded browser engine, which the host starts and which confines itself before it reads anything it was
sent. `no_new_privs`, a Landlock ruleset and a seccomp filter; no spawn, no work folder, no namespaces. It refuses a
process that already has a second thread and a second call, and it never returns half confined (a seccomp failure after
Landlock is on ends the process). `Sandbox::probe_engine` runs the profile on a canary in `adam-sandbox-exec
--engine-check` and returns a verdict for each layer (`EngineProbe`); the host combines it with its own namespace wall
(`EngineProbe::isolation`). What is allowed and denied, the three places that differ from the first spec, and the
limits: [the engine-process profile](../../../docs/reference/engine-process-profile.md).

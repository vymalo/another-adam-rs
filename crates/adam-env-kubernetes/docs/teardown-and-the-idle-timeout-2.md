# Teardown, and the idle timeout (2)

A pod that **no command used for `Settings::idle`** (900 seconds) is deleted by `reap_idle`, which `spawn_reaper` runs every
`Settings::reap_every`, and the next `ensure` makes another: the files are on the volume. The clock is this process's (every
`ensure`, `prepare` and `kill` of the run restarts it; a pod this process has not seen yet starts its clock when it is first
seen), the sweep only looks at pods whose `adam.vymalo.com/worker` annotation is this worker, and a pod is asked, with
`adam-exec active`, whether a command is still alive in it (a long build, or a command that outlives its call, a development server) before it is deleted: a busy pod restarts
its clock. A pod that cannot be asked stays for the next sweep. `None` never sweeps.

The session of a pod says the pod's UID (`EnvSession::instance`). The coder reads it to learn that the sweep made the pod
again, and runs the repository's lifecycle commands in it once more (ADR 0052).

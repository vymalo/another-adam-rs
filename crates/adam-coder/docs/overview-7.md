# Overview (7)

The setup survives a coder restart (ADR 0052, amended). The run's notes hold the record, `RunNotes::setup`
(`tools::notes::SetupNote`), on the volume. It names the plan's image, slot, file and file digest, and a state: `pending`,
`running` or `done` in a pod instance. The coder writes it before it touches the pod, before the first command and after the
last. If it cannot write the record before the commands, it refuses the call and runs nothing. `ToolEnv::session` and the tool
read the record once per process (`ToolEnv::restore_setup`). They read the plan again from the repository's file and tell the
environment the image and variables again. `done` in the pod that is there runs nothing. `done` in a pod that is gone, or
`pending`, runs the commands once. `running` in the pod that is there makes the pod again (`Environment::release`, then the
choice again). The commands then run in the new pod, because the dead process may have left a command in the old one. A file whose
digest changed while the coder was down is not the recorded plan, so the changed-file rule decides at that call. `off: true`
clears the record. There is no new trait method and no new RBAC. The notes file gains the optional field `setup`, and older

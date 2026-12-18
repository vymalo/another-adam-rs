# Tests (6)

* The git plan is decided once, at `SandboxPolicy::new` (a linked worktree's `.git` file is followed only when its
  directory is outside the folder and names the file back). A `.git` that **appears** where the policy found none makes
  the sandbox `Partial` until the host makes a new policy, with the person's say; nothing is deleted. A repository a
  command creates in a subfolder is not covered by the plan; the app's own git (next point) runs in the sandbox, so a
  repository like that cannot make it run a hook or a filter outside the walls.
* **The app's own git runs in this sandbox.** `adam-code-tools` runs `git` for its file tools (`ls-files`, `rev-parse`,
  `status`, `apply`). When the host attached a sandbox to the local agent (`EngineBuilder::local_agent_governor`, or
  `PersonDir::with_governor`), every one of those runs through the same sandbox (`Confine::confine_host`), **with the
  network off even when the person's `NetworkSwitch` is on**, from the empty environment and the flags it always had
  (`GIT_CONFIG_NOSYSTEM`, `core.hooksPath=/dev/null`, `core.fsmonitor=false`) plus `GIT_OPTIONAL_LOCKS=0`. It **fails
  closed**: a sandbox that cannot be made, or cannot hold the command, gives an error that says git was not run; there

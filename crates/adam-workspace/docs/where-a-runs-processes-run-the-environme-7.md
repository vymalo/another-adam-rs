# Where a run's processes run: the environment port (7)

* `Devcontainer::lifecycle` reads the commands of `onCreateCommand`, `postCreateCommand` and `postStartCommand`, in that
  order. A string is a shell line, an array is a program and its arguments, and an object runs its entries one after another
  by name. The other hooks are never read. It refuses a hook that is not a command, an empty or NUL-holding command, one over
  8 KiB, and more than 16 commands. `LIFECYCLE_TIMEOUT` (10 minutes in all) is the budget the caller keeps to. This crate runs
  nothing.
* `Devcontainer::variables` reads `containerEnv`, then `remoteEnv` over it, into `RepositoryVariables`: at most 64 names of
  letters, digits and `_`, values of 8 KiB without a NUL byte, `${...}` not expanded. `Debug` shows names only, and `digest()`
  tells two sets apart without a value. `ReservedVariables` is the list a repository may not set (ignoring case, by name or
  prefix); `RepositoryVariables::check` refuses the whole set and names the collision, never a value.
  `ReservedVariables::of_the_run_environment` is `DENIED_ENV` and `LD_*`.
* `Environment::set_variables` and `Environment::reserved_variables` have defaults: the first sets nothing and refuses a

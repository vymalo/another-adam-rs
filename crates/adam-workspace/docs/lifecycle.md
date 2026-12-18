# adam-workspace: lifecycle commands and variables

## `Devcontainer::lifecycle`

Reads `onCreateCommand`, `postCreateCommand` and `postStartCommand`, in that order. A string is a shell line, an
array is a program and its arguments, an object runs its entries one after another by name. Other hooks are never
read. It refuses a hook that is not a command, an empty or NUL-holding command, one over 8 KiB, and more than 16
commands. `LIFECYCLE_TIMEOUT` (10 minutes in all) is the budget the caller keeps to. This crate runs nothing.

## `Devcontainer::variables`

Reads `containerEnv`, then `remoteEnv` over it, into `RepositoryVariables`: at most 64 names of letters, digits and
`_`, values of 8 KiB without NUL, `${...}` not expanded. `Debug` shows names only, and `digest()` tells two sets apart
without a value.

`ReservedVariables` is what a repository may not set (ignoring case, by name or prefix).
`RepositoryVariables::check` refuses the whole set and names the collision, never a value.
`ReservedVariables::of_the_run_environment` is `DENIED_ENV` and `LD_*`.

`Environment::set_variables` and `reserved_variables` have defaults: the first sets nothing and refuses a non-empty
set, the second says what the run environment reserves. A wrapper must forward both (`HookedEnvironment` does;
`HidingEnvironment` adds the names it hides). Neither adds a required method.

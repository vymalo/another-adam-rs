# Sizes and shares

`parse_bytes("2GB")` (binary units), `parse_millicores("1.5")` or `("500m")`, `default_command_memory(ram)` (a quarter
of the RAM, at most 8 GB; 2 GB when the RAM is unknown) and `default_command_cpu(cores)` (half the cores, at least
one): how `COMMAND_MEMORY_MAX` and `COMMAND_CPU_MAX` are read and defaulted. The machine's RAM and core count are
arguments, so the crate stays free of I/O. `Budget::command_memory` and `command_cpu` are what **one command** may
use; the commands' pool is `Pool::Processes`, and `Pool::CommandMemory` is not asked by the process pool.

## The two rules a caller relies on

1. **A ceiling is lowered, never raised.** Build it once at the deployment; a folder's or a
   person's budget is combined with `Budget::lower`.
2. **A share is given back by dropping its permit.** Never call a release by hand: there is none.

`Budget::UNLIMITED` is the identity of `lower`: `UNLIMITED.lower(&x) == x` and
`x.lower(&UNLIMITED) == x`, so a deployment states only what it bounds.

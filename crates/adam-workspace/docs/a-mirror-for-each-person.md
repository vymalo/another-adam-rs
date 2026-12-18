# A mirror for each person

With `PERSON_MODE` on, a mirror is one person's: `git/p-<label>/...`. `Workspaces::sweep_idle_mirrors` removes idle ones, never one in use ([the page](../../../.agents/docs/reference/person-mirrors.md)).

## A slot's directory on each platform

`safe_fs::SlotDir` opens a slot's directory once and holds it. Everything the coder does in the slot is
relative to that held directory. A run cannot lead it elsewhere by renaming or replacing a name.
Each platform has its own implementation of the held directory (`safe_fs/slot_dir/unix.rs` and `windows.rs`,
ADR 0114 slice 5). The walk, the resolution of links and `SlotDir` itself are shared.

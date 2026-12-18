# Tests (4)

  `/etc/profile.d` are the sandbox's own and empty, and the `PATH` (the toolchains, then the system's) is set before the
  shell starts. Without one (`Partial`) the machine's files still run.
* **The person's cargo configuration does not stop a build.** `~/.cargo/config.toml` is read-only here and cargo reads
  it. The sandbox gives the command environment overrides (they win over the file), **only** where the configuration
  that applies (cargo's own order: the project's `.cargo/config.toml` files, nearest first, then the person's) would
  break in here: `build.target-dir` or `build.build-dir` outside the project become `<project>/target` and
  `<project>/target/build` (a path the project's own file puts inside the project still wins); a `rustc-wrapper` of
  `sccache` or `cachepot` (a cache folder and a socket the sandbox refuses) is switched off; a `[target.<triple>]`
  linker at a path the sandbox hides becomes `cc`; and with the network off `CARGO_NET_OFFLINE=true`, so a crate that
  is not in the cache fails at once with cargo's offline message instead of retrying a download. A variable the host set
  on the command is never replaced, and nothing is made writable that was not. Not covered: `include = [...]` files,

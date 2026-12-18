# Overview

`git` runs what a repository's configuration names: a `filter.<x>.clean` in a scratch project's `.git/config`, a
`textconv`, the configuration of an embedded repository that the coder's `git status`, `git add -A` or `git diff` enters.
Git has no switch that turns this off, and driver names are arbitrary, so it cannot be overridden key by key. The repositories
inside a run's working tree are written by the run. So the command has to run **where nothing secret can be read**: in this
crate's server, in a container of the coder's pod that has no Secret volume, no secret variable and no service-account token.

The crate is a library and two binaries, all in the coder image:

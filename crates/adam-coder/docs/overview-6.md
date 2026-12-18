# Overview (6)

`use_repository_environment` (`tools::environment`) also runs the repository's `onCreateCommand`, `postCreateCommand` and
`postStartCommand` in the new pod. They run once per pod, in 10 minutes in all. `ToolEnv::session` runs them again for a pod
the idle sweep made again. The code is `tools::lifecycle`, and `tests/repository_environment.rs` pins it.

# Repository variables (ADR 0052)

`containerEnv` and `remoteEnv` are added to the run container's `env` after the template's. `set_variables`
refuses the whole set when a name collides, ignoring case: with the template, a reserved name,
`GIT_CONFIG_*` or the two names `adam-exec` reads; or when the template uses `envFrom`.

The pod records names in `adam.vymalo.com/repository-env` and a digest of names and values in
`repository-env-digest`; no annotation holds a value. `ensure` recreates the pod when the digest differs. The
image annotation holds the image itself. A restarted coder adopts the pod, then at the run's next tool call
reads its setup record from the notes (so the chart needs no `patch` of pods) and re-tells the environment.

# Where a run's processes run: the environment port (6)

* `workspace_image` is the image the deployment pins by digest as the default dev container (ADR 0052 slice 7b). It serves a
  repository that opted in and has no `devcontainer.json`. The default is `None`. The `devcontainer` module also reads the
  opt-in (`workspace_opt_in`: the file `.adam/environment.json` with `{"workspace": true}`) and checks the pin
  (`check_pinned_image`: `<name>@sha256:<64 lower-case hex digits>`, never a tag).
* `EnvSession::image_digest` has a default that says `None`. A pod session says the digest the node pulled for its image
  (`sha256:` and 64 lower-case hexadecimal digits, ADR 0052). A run can then name the bytes that ran, not only the tag it asked
  for. An implementation that wraps a session must forward it (`HookedEnvironment` and `HidingEnvironment` do). It adds no
  required method (Rule 2).
* `EnvSession::instance` has a default that says `None`. A pod session says the pod's UID, which changes when the pod is made
  again under the same name (the idle sweep, a new image). The coder runs a repository's lifecycle
  commands once per instance (ADR 0052), so another instance is set up again. A wrapper must forward it
  (`HookedEnvironment` and `HidingEnvironment` do). It adds no required method (Rule 2).

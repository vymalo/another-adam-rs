# adam-workspace: images and `devcontainer.json` (ADR 0052)

- `set_image` is defaulted, and its default **refuses**: only an environment that runs a run in a pod of its own has
  an image to choose. An implementation records the choice where the run's state is, and makes the pod again when it
  differs. `repository_image_prefixes` says whether it can move a run to a repository's image at all: `None` cannot,
  `Some([])` can and the deployment allows none.
- The public `devcontainer` module reads the file: the specification's lookup, `customizations.adam.image` over
  `image`, and a refusal in words for a configuration that builds its image, uses Compose, names no image, names a path
  or a `${...}`, or names an image outside the prefixes.
- `workspace_image` is the image the deployment pins by digest as the default dev container (slice 7b), for a
  repository that opted in and has no `devcontainer.json`. Default `None`.
  `workspace_opt_in` reads `.adam/environment.json` with `{"workspace": true}`. `check_pinned_image` accepts only
  `<name>@sha256:<64 lower-case hex digits>`, never a tag.
- `EnvSession::image_digest` defaults to `None`. A pod session says the digest the node pulled, so a run can name the
  bytes that ran, not only the tag.
- `EnvSession::instance` defaults to `None`. A pod session says the pod's UID, which changes when the pod is made
  again under the same name. The coder runs a repository's lifecycle commands once per instance.

A wrapper must forward both (`HookedEnvironment` and `HidingEnvironment` do). Neither is a required method.

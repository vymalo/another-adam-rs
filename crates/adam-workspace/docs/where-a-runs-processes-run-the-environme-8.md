# Where a run's processes run: the environment port (8)

  non-empty set, the second says what the run environment reserves. A wrapper must forward both (`HookedEnvironment` does, and
  `HidingEnvironment` adds the names it hides). They add no required method (Rule 2).
* `ensure` may be slow (an image to build): it reports `EnvStep`s through `EnvProgress`, which the caller shows. It is
  single-flight per run, and a caller may drop its future.
* An implementation that runs processes elsewhere is a crate of its own (ADR 0009 of the orchestration layer: swapped at
  build time); this crate holds the port, `Local` and the reader of a `devcontainer.json` (`devcontainer`, public: the
  specification's lookup and the image a configuration names). [`adam-env-kubernetes`](../../adam-env-kubernetes/README.md)
  is the implementation that makes something: a run pod of the run's own (ADR 0019).
  **Breaking change (Rule 2):** `Environment::rebuild(run, use_default)` is gone (ADR 0052): an implementation stops
  compiling until it removes its override, and a caller uses `set_image` or makes the run's environment again through
  `release` and the next `ensure`.

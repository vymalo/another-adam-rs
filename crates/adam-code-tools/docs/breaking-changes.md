# Breaking changes

* `CodeWorkspace::after_write` is a **new required method** of the trait: every implementation must add it (the coder's
  `ToolEnv` and the testkit's `DirWorkspace`, this repository's only ones, have it). One that has nothing to do after a
  write returns `Ok(String::new())`.

* `CommandWorkspace::guard` and `CommandWorkspace::after_run` are **new required methods** (step 5c-1): every
  implementation of `CommandWorkspace` must add them (the coder's `ToolEnv` and the testkit's `DirWorkspace`, this
  repository's only ones, have them). One that watches nothing returns `Ok(Box::new(Unwatched))` and `Ok(String::new())`.
  `refusal_note` and `missing_tool_answer` are provided.

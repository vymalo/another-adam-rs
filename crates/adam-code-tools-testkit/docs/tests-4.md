# Tests (4)

before the guard, and a workspace whose `CommandLimits::output` says `on_error` for `run_command` (the coder's folder,
ADR 0090 slice T3) showing a call that gives none as one line, a call's `full` still winning and `run`'s default not
reaching it.
`tests/run.rs` does the same for `adam_code_tools::make::run`, the guard taken for a `Make`: files the guard saw change are
listed from `git status` (in a repository the test makes: exactly as git lists them, the first entry with its leading
space; with nothing listed in a repository, said as files ignored or back as `HEAD` has them; with no repository, that git
could not say) with the text of `after_run`
after them and `changed files: ...`; an unchanged run says git sees no change, and an unwatched one is the result alone,
both with `ran: ...`; a run that touched git (`undid a change to git made by: ...`) or after which git could not be read
(`could not check git after: ...; undid it`) is refused with the note, restored or not, and without the text of
`after_run`; a refusal of the guard is the answer with the note and nothing runs; the refusals before the guard (also a
place that may only be read) have no note, take no guard and call no `after_run`; for every run that ran, the calls are

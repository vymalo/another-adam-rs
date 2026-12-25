# adam-service: memory and promotion

- `default_si_memory_dir` is where L1 lives when `SI_MEMORY_DIR` is unset: a `memory` folder in `$STATE_DIRECTORY`,
  else `$XDG_STATE_HOME/adam`, else `.adam` under the agent folder (in the working directory with none).
- `parse_reviewer_model` and `reviewer_model` read `MEMORY_PROMOTION_REVIEWER_MODEL`, `_BASE_URL`, `_API_KEY` and
  `_WIRE`. The promotion pass's judge is a model of its own, all or nothing: never the deployment's gateway and key lent
  to another alias. The deployment's model judges only when none is configured.
- `memory_scopes_of(per_person, agent)` says whose memory a run works in. With `PERSON_MODE` on, each verified person has
  their own with the agent and a run with no verified person has none. With it off, the memory is the calling server's.
- `promotion_evidence(store, scope, settings)` builds the `Evidence` adapter the store of `MEMORY_URL` names
  (PostgreSQL, which creates its table, MongoDB or Redis), or `None` when none is named or it cannot be reached. Both
  binaries so file the evidence in L2.
- `with_promotion(agents, PromotionRun { pass, schedule, audience, timeout })` registers the promotion run of the agent
  (`PromotionAgent`, ADR 0096) on its runtime and adds the `promotion` worker component, which makes the open run match
  the cron at start. Both binaries call it when `MEMORY_PROMOTION` is not `off`.

# The A2A server: evidence to check

For people: [The A2A server](../../../docs/reference/a2a-server.md), which says what a client sees. This page holds the
evidence behind its document section and the procedure a change runs.

## The committed document

`docs/api/a2a-server.openapi.json` is what `openapi::document(&card, flags, signed)` in
`crates/adam-a2a/src/openapi.rs` builds for one fixed card — `bearer: true`, `push: false`, `extended: false`,
`signed: false` — so the file moves only when the code does, never when a deployment's card changes. It is held equal to
the code by a **unit test** in that module (`mod tests`, `the_committed_document_is_the_one_the_code_builds`), not an
integration test: `document` is `pub(crate)` and an integration test cannot call it.

Rewrite the file with the repo's golden convention (`adam-assembly`, `adam-agent-fs` and `adam-plugin` do the same):

```sh
ADAM_UPDATE_GOLDEN=1 cargo test -p adam-a2a --lib the_committed_document_is_the_one_the_code_builds
```

The drift test's failure message names that command. Keys come out sorted because `serde_json`'s `Map` is a `BTreeMap`,
so the file is byte-stable and is reviewed by its diff, not by reading it.

**Proven:** with `info.version` set to `9.9.9`, the test failed with
`docs/api/a2a-server.openapi.json no longer matches crates/adam-a2a/src/openapi.rs; regenerate it with …`; regenerated
afterwards, byte-identical to the first write (vymalo/another-adam-rs#441, squash `f9595722`).

## `start.config` of `child-sessions/v1` (ADR 0054)

For people: [the `start.config` paragraph](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#child-sessions-child-sessionsv1) of the
page above. `parse_config` in `crates/adam-a2a-runtime/src/child_sessions.rs` reads the thirteen members (eight numbers,
`reasoningEffort` as one of the seven level words, `temperature` as a number with a fraction, `tools` and `denyTools` as
lists of non-blank strings, and `sessionSend` as a boolean) and calls the one `SessionBounds::admit` the model's tool calls;
`put_header` writes `vymalo.session.tools` into every round a person starts, **over** the message's own context, and the loop
reads the lists from the round's session header first (`crates/adam-llm-agent/src/session_tools.rs`).

* **What differs between roles is the tool names**, never the numbers. A control plane's bounds (`AgentDef::session_bounds`)
  carry `tools: []`, `tools_complete: false`: shape only. A worker's carry the names of the bound node and of every source
  that declares them (`ToolSource::declared`), and `tools_complete` only when every source of the node does. A declared name
  may be a **shape** (ADR 0054 amended 2026-11-28, ANR-1390): `*__*` stands for a relayed `<server>__<tool>`, and
  `SessionBounds::admit` (`crates/adam-runtime/src/session.rs`, `selects`) admits an entry that selects a concrete declared
  name with its pattern or that a declared shape matches as a string. The coder and the folder agent add the thread-tools
  source, which declares the contract's tools it knows by name and `*__*`, so **their sets are complete**: a `tools` entry
  that selects nothing is refused there, `github__*` is admitted, and a concrete `denyTools` name no tool has is still
  refused (ANR-1319, ANR-1390). A source that answers `Declared::Unknown` still leaves a set incomplete and the check
  shape-only.
* **Tests:** `child_sessions.rs` unit tests `a_start_takes_tools_and_deny_tools_as_lists_of_names`,
  `a_remote_helper_refuses_tools_and_deny_tools`, `a_round_carries_the_tools_its_header_narrows_over_what_the_message_said`;
  `adam-runtime` `session.rs` `an_incomplete_set_refuses_a_concrete_deny_entry_it_does_not_know_and_checks_no_pattern`,
  `a_complete_set_checks_patterns_and_allow_entries_too`, `a_declared_shape_admits_a_relayed_servers_tools`;
  `adam-assembly/tests/session_bounds.rs` `an_agent_with_a_source_has_an_incomplete_set_that_still_catches_a_deny_typo`,
  `a_source_that_declares_a_shape_makes_the_set_complete_and_admits_a_servers_tools`; `bin/adam-agent/tests/agent.rs`
  `a_helpers_bounds_are_complete_and_admit_a_relayed_servers_tools`; `crates/adam-coder/tests/agent_files.rs`
  `the_helpers_bounds_are_complete_and_admit_a_relayed_servers_tools`.

## A session's `reasoningEffort` (ADR 0063, ADR 0054 slice 12a)

For people: the same [`start.config` paragraph](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#child-sessions-child-sessionsv1).

* `SessionConfig::reasoning_effort` (`reasoningEffort` on the wire and in the header) is checked by **shape** in
  `SessionBounds::admit` (`crates/adam-runtime/src/session.rs`): one of the seven `ReasoningEffort` words, and any other
  word is refused by name with the seven named (`words_sentence`). Whether the helper's alias *declares* that level is a
  fact of the deployment, so it is refused at the next model call (`LlmAgent::model_turn`,
  `crates/adam-llm-agent/src/agent/model_turn.rs`), naming the alias and the levels its `ModelProfile.reasoning_efforts` declares; an
  alias that declares none refuses any. Unset sends nothing (no default), and the newest message's own level
  (`vymalo.reasoning_effort` in the context, ADR 0063) wins over the session's, so the session's is not refused when the
  message names one. The round reads it in `live_model`; the compaction summary asks for no level whatever the session
  set (ADR 0063 decision 6). A remote helper refuses the option with the others (`REMOTE_REFUSED`).
* **Tests:** `adam-llm-agent/tests/session_limits.rs` `a_sessions_reasoning_effort_is_sent_on_every_call_of_the_round`,
  `an_unset_reasoning_effort_sends_nothing`, `a_level_the_alias_does_not_declare_is_refused_with_its_levels`,
  `an_alias_that_declares_no_levels_refuses_any_reasoning_effort`; `adam-runtime` `session.rs`
  `a_reasoning_effort_outside_the_levels_is_refused_by_name`, `a_reasoning_effort_round_trips_as_camel_case`;
  `adam-a2a-runtime` `child_sessions.rs` `a_reasoning_effort_is_a_word_admitted_by_its_shape` and the remote-helper case.

## A session's `sessionSend` (session messaging, card C11, ANR-1725)

For people: the same [`start.config` paragraph](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#child-sessions-child-sessionsv1).

* `SessionConfig::session_send` (`sessionSend` on the wire and in the header) is a **boolean**: the person's switch on the
  session's `session_send` tool. `false` makes the tool refuse with a `not_delivered` the model reads; absent and `true`
  let it send, when the agent's folder offers the tool at all (`tools:`). It only narrows: a session cannot widen a folder
  that does not offer the tool. `SessionBounds::admit` does not range a boolean, and `SessionPatch` does not carry it, so an
  edit cannot change it: it is set when the session starts.
* The card's `agents[].config` does **not** list it: a boolean is neither of the contract's two forms (a range of whole
  numbers, a set of names). A client that knows the option sends `true` or `false`; one that does not leaves it out, which
  is `true`. This is the one option the front takes and the card cannot say.
* **Tests:** `adam-runtime` `session.rs` `a_session_send_switch_round_trips_as_camel_case`;
  `adam-a2a-runtime` `child_sessions.rs` `a_session_send_switch_is_a_boolean`;
  `adam-llm-agent/tests/session_send.rs` `a_switch_that_is_off_refuses_the_send_with_a_reason_the_model_reads`.

## A session's `temperature` (ADR 0054 slice 12b)

For people: the same [`start.config` paragraph](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#child-sessions-child-sessionsv1).

* `SessionConfig::temperature` (`temperature` on the wire and in the header) is a **number with a
  fraction**; `parse_config` checks only that shape, and `SessionBounds::admit` does **not** range it
  — the range is a fact of the deployment's profiles. The round sets `ModelRequest.temperature`
  from it, and `LlmAgent::model_turn` (`crates/adam-llm-agent/src/agent/model_turn.rs`) refuses a value outside
  the alias's `ModelProfile.temperature` (`min..=max`, 0.0 to `MAX_MODEL_TEMPERATURE`) — or any value
  when the alias declares none — naming the range. Unset sends nothing (no default). A remote helper
  refuses the option with the others (`REMOTE_REFUSED`).
* `SessionConfig` is **`PartialEq`, not `Eq`** because of the `f32`; `SessionHeader` and
  `SessionEditRequest` follow. `SessionPatch` does not carry it, so an edit cannot change it and
  `apply` keeps the base's value.
* **Tests:** `adam-llm-agent/tests/session_limits.rs` `a_sessions_temperature_inside_the_alias_range_is_sent_on_every_call`,
  `an_unset_temperature_sends_nothing`, `a_temperature_outside_the_alias_range_is_refused_with_the_range`,
  `an_alias_that_declares_no_temperature_range_refuses_any`; `adam-runtime` `session.rs`
  `a_temperature_round_trips_and_admit_does_not_range_it`; `adam-a2a-runtime` `child_sessions.rs`
  `a_temperature_is_a_number_with_a_fraction` and the remote-helper case; `adam-model` `profiles.rs`
  `a_temperature_range_is_zero_to_two_with_min_at_most_max`.

## A session's `skills` (ADR 0054 decision 4, slice 7, `skills` half)

For people: the same [`start.config` paragraph](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#child-sessions-child-sessionsv1) — it
says `skills` is an option of the model's tools and not of `start.config` yet, and that `instructions` is taken by neither
the front nor the tools.

* `SessionConfig::skills` (`skills` on the wire, camelCase in the header too) is held by `SessionBounds::admit`
  (`crates/adam-runtime/src/session.rs`, `admit_skill_names`): at most `MAX_SESSION_SKILLS` (32) names of at most
  `MAX_SESSION_SKILL_CHARS` (128) characters, none blank, and each one a name of `SessionBounds::skills`. That set is
  `skills::selected_names` (`crates/adam-assembly/src/skills.rs`) from the subagent's `skills:` **alone**, so a control plane
  that binds no agent knows it as a worker does; it is complete by construction. A remote subagent refuses the option by name
  (`REMOTE_REFUSED` in `crates/adam-llm-agent/src/sessions.rs`). `clamp` keeps the selection, and it is a *next round* option
  (`SessionConfig::next_round_only`, `adopted_mid_round`).
* The prompt is composed per request: `Node::prompt` (the folder's text), `Node::catalog` (`skills::PromptCatalog`, whose
  `section(Some(names))` filters the loadable entries and **keeps every preloaded body**) and `Node::tail` (the session tools'
  guide), joined by `adam_llm_agent::system_prompt` at `LlmAgent::system_for` and at `AgentInfo::prompt`, so a root and a
  narrowed session share one renderer. `ToolCtx::skills` carries the list into `load_skill` and `read_skill_file`, which answer
  `SkillError::NotInSession` (a result with `is_error`, never `Err`) for a name it does not list — **except a preloaded one**:
  `in_session` (`crates/adam-assembly/src/skills.rs`) lets a preloaded name through whatever the selection says, since its
  body is in the prompt, so `read_skill_file` reads its files as it did before the option existed and `load_skill` on it
  answers `AlreadyLoaded`.
* **Evidence:** `adam-runtime` `session.rs` `a_skill_outside_the_folders_selection_is_refused_with_the_list`,
  `a_skills_entry_is_held_to_its_shape`, `skills_count_as_set_and_survive_a_clamp_and_an_edit`;
  `adam-assembly/src/skills.rs` `a_sessions_selection_leaves_an_unlisted_skill_out_of_the_catalog`,
  `a_sessions_selection_keeps_a_preloaded_skill_in_the_prompt`, `load_skill_refuses_a_skill_the_session_does_not_list`,
  `a_narrowed_session_reads_a_preloaded_skills_files`;
  `adam-llm-agent/src/catalog.rs` `the_three_parts_are_joined_with_a_blank_line_and_an_empty_one_is_left_out`,
  `src/agent.rs` `a_sessions_instructions_follow_the_folders_under_a_heading` and
  `a_sessions_skills_narrow_the_catalog_and_the_text_follows_it`, and `tests/sessions.rs`
  `a_start_with_skills_narrows_the_sessions_catalog` (a `skills` a start asks for reaches `config_of`, `admit`, the header and
  the round's catalog, and a name outside the folder's selection and any selection on a remote subagent are refused).
  The refusal was seen red: with the
  `in_session` check deleted from `LoadSkill::call`, `load_skill_refuses_a_skill_the_session_does_not_list` failed on
  `assert!(refused.is_error)` (the call returned the body of `b`). ADR 0044's prefix test is unchanged; the golden
  file moved by one clause only — `skills` added to the guide's `Options of config` line, because it is a `config` option
  now — and by nothing the base/catalog/tail split does.

## `edit` of `child-sessions/v1` (ADR 0054 decision 11, slice 4)

For people: [the `edit` paragraph](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/reference/a2a-server.md#child-sessions-child-sessionsv1) of the page
above. `parse_edit` in `crates/adam-a2a-runtime/src/child_sessions.rs` reads `metadata[URI].edit {config}` — one member,
`config`, an object of the same camelCase options `start.config` takes, where `null` is a **reset** — and refuses a message
that asks two of `start`, `close` and `edit`. `asked` answers `Asked::Edit {patch}`, `submit_child` passes it to
`message_to_session`, and that function does what `subagent_edit` does, in the same order and with the same function:
`SessionBounds::clamp` the session's config to the bounds of now, `SessionPatch::apply` the patch over it,
`SessionBounds::admit` the result, and rewrite the refusal's `config.<snake>` words to `edit.config.<camel>`.

* A **working** round gets an `Inbound::new(SESSION_EDIT_KIND, SessionEditRequest {config, by: Person, members})` with the
  message id; an **idle** session gets a round of `editing_round_payload(&header)` through `next_round`. Both count toward
  `max_rounds` (`countable_rounds` counts an editing round: it is not `closing && !closed`), and neither is refused by the
  round cap — as a close is not: an editing round spends no model call, and the cap still bounds the rounds that do.
* The edit is handled **above** the spent check: raising the `tokenBudget` of a session that spent it is what the option is
  for, so a message to a spent session is `UnsupportedOperation` while an edit of it is accepted (a close is exempt there
  too). An empty `edit.config` is `InvalidParams`, as the tool refuses it, so it records no edit and spends no round.
* **A person may not edit a session they may not write to** (ADR 0089, amended 2026-11-28): `refused_to_the_person` runs
  after the closed check and **before** the edit, so an agent's `sealed` (or working `one_shot`) session refuses an `edit`
  with the words of a message (`session <id> is sealed: ...`). An edit never changes `mode`: `SessionPatch` has no such
  member, and `parse_edit` refuses an unknown one. Test: `a_sealed_or_one_shot_session_of_the_agent_refuses_the_persons_message_and_steer`.
* `SessionEditRequest` is the whole admitted config, so the round applies it and never merges; `by: Person` is what
  `SessionHeader.edits` records.
* **Evidence:** `crates/adam-a2a-runtime/tests/child_sessions.rs` `an_edit_of_an_idle_session_is_a_round_that_calls_no_model`
  (the editing round, `header.config`, `edits[0].by == Person`, the next round runs with it),
  `an_edit_of_a_working_session_is_delivered_into_its_round` (delivered, no new round, the reader applies it),
  `an_edit_past_a_bound_is_refused_and_changes_nothing` (`InvalidParams` naming `edit.config.maxTurns`),
  `an_edit_that_asks_two_things_or_names_no_option_is_refused` (two of three, and `config: {}`),
  `an_edit_raises_the_budget_of_a_session_that_spent_it`; `crates/adam-runtime/src/session.rs`
  `a_patch_sets_resets_and_leaves_the_rest`, `an_edit_of_a_running_round_adopts_next_model_call_options_only`,
  `a_header_keeps_the_last_sixteen_edits`, `an_edit_a_round_never_read_is_applied_by_its_reader`,
  `an_editing_round_says_edit_and_carries_its_header`; `crates/adam-llm-agent/tests/sessions.rs`
  `an_edit_of_a_working_round_changes_its_next_model_call`, `an_edit_of_an_idle_session_is_a_round_that_calls_no_model`,
  `an_edit_past_a_bound_is_refused_and_changes_nothing`, `a_retried_edit_applies_once`,
  `an_edit_of_instructions_applies_from_the_next_round`.
* **Not verified without a compiler:** the five front tests above were written but not run (ANR-216); the runtime and
  `adam-llm-agent` cases are the same.

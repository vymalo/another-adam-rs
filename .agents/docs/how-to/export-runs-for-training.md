# Export runs for training: invariants, gates and evidence

For people: [Export runs for training](../../../docs/how-to/export-runs-for-training.md). That page decides. This one gives
the invariants to check on a change to the exporter, the commands to run, and where each claim stands in the code. The
decision is [ADR 0087](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/docs/decisions/0087-runs-are-exported-as-training-records.md); the crate is
[`adam-export`](../../../crates/adam-export/README.md). Written on 2026-11-27 against the working tree on `f69e6ea` plus
the slice E1 and E2 change. Updated the same day for slice E5 (per-turn samples) on `3bc7997` and for the ports
and adapters on `6a859c0`. Updated on 2026-11-28 for slice E4 (the outcome contract) on `27afaae`. Line numbers move, so
the function names are the anchors.

## The gates

```sh
cargo fmt --all --check
cargo clippy -p adam-export --all-targets --locked -- -D warnings
cargo test -p adam-export --locked
cargo test -p adam-export-testkit --locked                           # the port suites against RuntimeSource and JsonLines
cargo test -p adam-llm-agent --test recorded_request --locked        # the per-change request list (slice E5)
cargo test -p adam-service --features export --lib export --locked   # --samples, --max-tokens, --verified-only
cargo test -p adam-coder --lib checks::tests --locked                # the checks artifact is the outcome contract
cargo test -p adam-coder --test tools --locked -- pull_request       # the pull_request artifact's commit and verified
cargo clippy --workspace --all-targets --locked -- -D warnings      # the binaries' subcommand
cargo nextest run -p adam-agent -p adam-coder --locked              # the subcommand's tests
sh tools/release/check-versions.sh                                  # a new path dependency with a version is marked
node tools/docs-check/check-docs.mjs
```

No test of the crate needs a database. The crate README is not its rustdoc (`lib.rs` has its own `//!` text), so its
blocks are not doc-tested.

## Evidence

| Claim | Test |
|---|---|
| a conversation becomes chat messages: pseudonymous ids, tool calls with JSON-text arguments, images as `[image]`, artifacts | `convert.rs` `a_conversation_becomes_chat_messages` |
| reasoning only when asked | `convert.rs` `reasoning_is_kept_only_when_asked` |
| `models` are the turns' aliases and both sides of the fallback | `convert.rs` `models_are_the_turns_and_the_fallback` |
| a summary marks the record `compacted` | `convert.rs` `a_summary_marks_the_record_compacted` |
| `ExportOptions::current` adds a system message and tools, `tools_source: current` (the CLI has no flag for it) | `convert.rs` `the_current_shape_adds_a_system_message_and_tools` |
| a run's recorded request becomes the system message and `tools`, `tools_source: recorded` | `tests/export.rs` `a_stack_filter_keeps_the_run_that_read_the_manifest`; the recording itself: `adam-llm-agent` `tests/recorded_request.rs` |
| a failed run's error is scrubbed | `convert.rs` `a_failed_run_keeps_its_error_scrubbed` |
| N answers are N samples, each prefix the history before its answer, pairs intact, tools per turn from `requests` | `sample.rs` `each_answer_is_a_sample_with_its_prefix_and_its_turns_tools` |
| without a recorded request the samples fall back to current or none and are not exact | `sample.rs` `without_a_recorded_request_no_sample_is_exact` |
| a compacted run's samples start at the marker, the kept answer is context, lost turns counted | `sample.rs` `a_compacted_run_starts_at_the_marker_and_counts_what_it_lost` |
| a later shortening clears `exact` on the earlier samples | `sample.rs` `a_later_shortening_makes_the_earlier_samples_inexact` |
| the reports message is not a target; a popped thinking-cut turn still counts; too many answers clear `exact` | `sample.rs` `the_reports_message_is_context_and_a_cut_turn_still_counts` |
| the closing answer is asked with `CLOSING_TURN` | `sample.rs` `the_closing_answer_is_asked_with_the_closing_instruction` |
| a `wait_<turn>` read clears `exact`; one that names another turn clears it for the run | `sample.rs` `a_read_the_loop_added_marks_its_answer_or_the_run_inexact` |
| the estimate is characters / 4 | `sample.rs` `the_estimate_is_a_quarter_of_the_characters` |
| turn mode end to end: two calls are two samples, recorded tools, `train_on: "last"`; run mode says `assistant`; a budget keeps the first | `tests/export.rs` `a_turn_export_writes_one_sample_per_answer` |
| `requests` gets one entry per change, the same list after a replayed commit, one entry when nothing changes; an older state keeps its bytes | `adam-llm-agent` `tests/recorded_request.rs` `tools_that_change_mid_run_record_one_request_per_change`, `the_last_call_names_its_prompt_and_tools_stored_once`, `a_replayed_call_names_the_same_request_without_the_model`, `a_state_from_before_decodes_and_writes_the_same_bytes`; the rule and the cap: `conversation.rs` `a_request_is_listed_once_per_change_and_the_list_is_bounded` |
| `--samples run\|turn` and `--max-tokens N` parse strictly (64 otherwise) | `adam-service` `src/export.rs` `samples_and_a_token_budget_read`, `no_flag_exports_every_agent_s_finished_runs_to_standard_output` |
| several stores into one sink: labels in `source`, the summary of both, the same id alone and together, an unnamed source among several refused | `tests/export.rs` `two_stores_export_into_one_sink_with_their_labels_and_linked_ids` |
| `export_runs` is the `Exporter` over one unnamed `RuntimeSource` into `JsonLines`, byte for byte | `tests/export.rs` `export_runs_is_the_exporter_over_one_unnamed_runtime_source` |
| a record without a source is the line the exporter wrote before the ports | `convert.rs` `a_record_without_a_source_is_the_line_it_was` |
| several sources need labels of their own, not blank | `export.rs` `several_sources_need_labels_of_their_own` |
| the contract: a pull request is its number, a pseudonym of its repository and `verified`; the last report wins, one per repository and number; what is not the contract is not read; the checks are the last verdict and two counts | `outcome.rs` `a_pull_request_is_its_number_its_repository_s_pseudonym_and_whether_it_was_verified`, `the_last_report_of_a_pull_request_wins_and_each_pull_request_is_listed_once`, `what_is_not_the_contract_is_not_read`, `a_verified_flag_that_is_not_true_is_not_verified`, `the_checks_are_the_last_verdict_and_the_counts` |
| the record carries the outcome, with neither host nor owner; `verified_only` keeps only all-verified runs; a run with no contract artifact is byte-identical | `convert.rs` `the_outcome_contract_adds_the_pull_requests_and_the_checks`, `verified_only_keeps_a_run_whose_every_pull_request_was_verified`, `a_record_without_a_source_is_the_line_it_was` |
| end to end: a tool's artifacts read back from the store, the repository a pseudonym, `verified_only` | `tests/export.rs` `the_outcome_says_whether_the_pull_request_was_verified` |
| a source yields a run's JSON artifacts, data and order kept | `adam-export-testkit` `a_run_keeps_its_json_artifacts_in_order` |
| `--verified-only` parses and takes no value | `adam-service` `src/export.rs` `every_flag_reads`, `a_wrong_command_line_is_a_usage_error` |
| the coder emits the contract: `commit` the gate's head, `verified` true on green, false on accepted red and on a base failure | `crates/adam-coder/tests/tools.rs` `open_pull_request_needs_a_push_and_green_checks_and_is_idempotent`, `commit_and_push_opens_the_pull_request_in_the_same_call`, `a_commit_and_push_with_pull_request_refuses_red_or_stale_checks`, `a_pull_request_opens_for_a_failure_the_base_has_too`; `src/tools/checks.rs` `the_artifact_is_the_export_contract` |
| `JsonLines`: one line per record, in order; `finish` twice is fine; a put after it is `Internal`; a refused write `Transient` | `sink.rs` `each_record_is_one_line_of_json_in_order`, `a_refused_write_is_transient` |
| `RuntimeSource` passes the source suite (disjoint pages, the cursor, skips counted, the query, the bookkeeping) | `adam-export-testkit` `tests/runtime_source.rs` (`source_conformance!`), and `a_cursor_it_did_not_make_is_invalid` |
| `JsonLines` over a `BufWriter` passes the sink suite (order, `finish` flushes and is idempotent, a put after it refused, a whole record) | `adam-export-testkit` `tests/json_lines.rs` (`sink_conformance!`) |
| `lang` from paths and commands, not from a URL | `facets.rs` `a_path_and_a_command_say_the_language` |
| `dep` from a `Cargo.toml`, with a line-number prefix, target tables and `[dependencies.<name>]` | `facets.rs` `a_cargo_manifest_names_its_dependencies` |
| `dep` from `use` and `extern crate`, `_` read as `-` | `facets.rs` `a_use_line_names_its_crate` |
| `dep` from a `package.json` | `facets.rs` `a_package_json_names_its_dependencies` |
| a person's text is not read for facets | `facets.rs` `what_a_person_wrote_is_not_read` |
| `--require` is `kind=value`, the value lower-cased | `filter.rs` `a_requirement_is_kind_equals_value` |
| the default filter keeps `done` only; `since` is inclusive | `filter.rs` `the_default_keeps_finished_runs_only` |
| the pseudonym is HMAC-SHA256 | `pseudonym.rs` `the_mac_is_hmac_sha256`, `a_long_key_is_hashed_first` (RFC 4231 cases 2 and 6) |
| a pseudonym depends on the key and the kind; `Debug` hides the key | `pseudonym.rs` `a_pseudonym_depends_on_the_key_and_the_kind` |
| the well-known token shapes and a URL's password are removed | `scrub.rs` `every_known_shape_is_removed`, `a_url_keeps_everything_but_its_password` |
| ordinary text is not copied; a closure is a `Scrub` | `scrub.rs` `ordinary_text_is_borrowed`, `a_closure_is_a_scrub` |

The crate's integration tests (`crates/adam-export/tests/export.rs`, among them
`a_stack_filter_keeps_the_run_that_read_the_manifest`) drive `export_runs` and the `Exporter` over a runtime end to end; the binaries'
tests cover the subcommand. Add each new one to this table by name.

## Known limits of per-turn samples

Three cases are not detectable from the state, so they are not marked:

* An answer the loop dropped as stale (a lost commit, then a message; `agent/model_turn.rs`, `answered_stale`). It shifts the
  placement of the earlier answers in a continued or compacted run. In a run from nothing the count catches it.
* The reports a stale answer with calls was told are not in the history.
* A call whose request recording failed while the tools changed reads the entry before.

Each is rare and fail-open by design (E3).

## Unverified

* That the OpenAI chat shape of a record is what the chat templates of Qwen and the common SFT tools accept. It is from
  memory (ADR 0087 decision 2), not checked against each trainer's current documentation.
* The benchmark harness drops and recreates its slot's database before each run (`bench/postgres-init.sql`'s comment,
  `resetDatabase` in `bench/lib/stack.mjs`). Its runs therefore cannot be exported after the fact. This is *verified*
  by reading them on 2026-11-27, not by running the harness.

## More

These sections left this page on 2026-12-03 to keep it short. Read them in [the last full version of this page](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/how-to/export-runs-for-training.md):

- [Invariants to check on a change](https://github.com/vymalo/another-adam-rs/blob/1b32453f42d2c7533e081e600c58c1461055b2d3/.agents/docs/how-to/export-runs-for-training.md#invariants-to-check-on-a-change)

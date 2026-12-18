# Implementations (2)

`cargo test -p adam-budget` runs the unit tests of the budget, the refusals and the permit:
`unlimited_is_the_identity_of_lower`, `lower_takes_the_smaller_of_every_count_and_rate`,
`a_ratio_applies_without_overflow`, `a_pool_limit_is_its_field_in_its_unit`,
`every_pool_has_a_setter`, `every_refusal_has_a_class_and_no_new_one`,
`a_permit_releases_once_and_frees_its_share_on_drop`, `a_usage_adds_up_by_pool` and
`a_pool_names_itself_for_a_metric`, `no_limit_is_not_a_zero_limit` (ADR 0065 decision 9: a
budget that sets nothing reports `Unlimited` for every pool, a pool set to zero stays `AtMost(0)`)
and `a_limit_names_itself`, plus `the_rule_table_lowers_by_each_reading_and_never_below_one_run`
(the pure table, each switch, the floor of one). The behaviour of `Throttled` over a real admission
is in [`adam-admission-local`](../../adam-admission-local/README.md)'s `tests/device.rs`.

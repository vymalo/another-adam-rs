# Environment

None.

## Tests

`cargo test -p adam-device-state` runs, in `tests/conformance.rs`, the suite
[`device_state_conformance!`](../../adam-device-state-testkit/README.md) against `FakeDevice`, plus:

* `a_push_changes_one_reading_and_leaves_the_others`;
* `a_fake_on_battery_says_the_charge_is_low` and `a_hot_fake_says_the_device_is_hot`, the
  predicates `adam_budget::DeviceRules` reads;
* `a_push_on_one_thread_is_read_on_another`.

The unit tests cover the charge's clamp, `is_low` on mains and in low-power mode, the labels, and
the fake's setters.

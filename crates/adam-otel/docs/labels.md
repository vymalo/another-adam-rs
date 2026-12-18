# OTel: labels and dashboards

## Labels are types

[`labels`](../src/labels.rs) holds closed sets: `RunState` (the four `RunStatus` states, held by a test), `StorePool`,
and `Name` for names a deployment declares (a tool, a model alias): `[a-z0-9._-]`, at most 64 bytes. A value outside a
set cannot be built, so no id, token or amount travels as a label by accident. The shape check is not a secret filter,
since a token can have a name's shape. The closed set keeps secrets out.

## Dashboards

`tests/dashboards.rs` loads `deploy/dashboards/*.json`. It fails when a panel queries a metric not in the catalogue, or
a label the instrument does not declare, in any PromQL form (`by`, `without`, `on`, `ignoring`, `group_left`,
`group_right`, the four matchers) and in `label_values(…)`. `label_replace` and `label_join` fail it outright.

The dashboards are generated: `tools/dashboards/<name>.py` writes `deploy/dashboards/<name>.json`,
`cargo xtask ci dashboards` runs them, and CI fails on a difference. `deploy/dashboards/README.md` says what each
shows.

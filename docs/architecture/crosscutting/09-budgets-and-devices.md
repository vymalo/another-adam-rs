# Budgets, devices and replicas

The ceiling comes from the deployment or the device. A folder's or a person's budget joins it with `Budget::lower`, which takes the smaller value field by field, so nothing built from it can raise what the deployment allows.

In an embedded engine the host's device lowers admission further, at each ask and never below one run. `Engine::set_device_state` pushes the readings and `adam_budget::Throttled` applies the `DeviceRules` table:

| Device reading | Admission |
|---|---|
| battery below 20 %, or low-power mode | one `Pool::Runs` at a time |
| thermal `Serious` or hotter | new `ModelCalls` and `ToolCalls` asks are held; the tool loop's wait lets them through after a minute |

`LocalAdmission` is one process and persists nothing: two replicas each admit up to the whole budget. Counting them in the store (`StoreAdmission`) is undecided.

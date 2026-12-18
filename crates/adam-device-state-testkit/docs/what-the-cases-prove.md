# What the cases prove

| Case | What it proves |
|---|---|
| `reports_the_pushed_readings` | the four readings the host pushed are the four the port reports, field by field |
| `every_named_reading_is_reported` | every value ADR 0065 names — five power readings, four thermal states, three network states, three memory pressures, in every combination — is reported faithfully (a dropped field or one value mapped onto its neighbour fails) |
| `reading_twice_agrees` | an unchanged device reads the same again and again, so a fabricated or rotating value fails |
| `another_thread_reads_the_same` | the port is `Send + Sync`: a reader on another thread sees the pushed readings |

## `Plan`

`Plan::new(readings)` is one set of readings. `Plan::default()` is `DeviceReadings::NOMINAL`.
`Plan::every()` is the cross product of the values the ADR names, which is what the second case
walks. `Plan` is `#[non_exhaustive]`: a new field does not break a caller that reads one.

# Where it sits (4)

`MODEL_PEAK_HOURS` (`model.peak_hours`; unset by default; ADR 0098 slice D8, e.g. `Mon-Fri 01:00-04:00,06:00-10:00 UTC`) becomes `ModelConfig::peak_hours` (a new public field: struct literals break), parsed by `adam_model::PeakHours::parse` (UTC only, no holiday calendar, nothing built in); any other form is a startup problem (exit 78). `ModelConfig::client` then wraps the client of any wire in `adam_model::OffPeakClient`, so it declares `Mechanism::OffPeak`; the hours attach to the one gateway the deployment configures. Unset, nothing is declared and nothing changes.

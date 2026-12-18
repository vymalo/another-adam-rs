# adam-llm-agent: off-peak hours

ADR 0098, slice D8.

A call resolves to `Mechanism::OffPeak` when the client has `MODEL_PEAK_HOURS` (`OffPeakClient`). The turn then reads the journaled clock:

- Inside peak hours it makes **no call**. It parks (`Flow::Sleep`) until `PeakHours::next_off_peak(now)`, which is the run's due time (ADR 0060). The step `off-peak:<turn>` says why.
- Outside peak hours it calls at once.

A replay computes the same wake.

- An `Interactive` call never waits. A ceiling below `Deferred` streams at once with the usage note.
- A job that expired and is re-asked one level more immediate is made now, never held.
- When a client serves a tier and off-peak hours, `deferred_order` (`MODEL_URGENCY_DEFERRED_ORDER`) decides. `TierFirst` (default) makes one tier request and never parks. `OffPeakFirst` parks.

Tests: `tests/off_peak.rs`.

# Off-peak hours

ADR 0098, slice D8. When a call resolves to `Mechanism::OffPeak` (the client got the deployment's `MODEL_PEAK_HOURS`, `adam_model::OffPeakClient`), the turn reads the journaled clock (`Ctx::now_journaled`) first.

- **Inside peak hours** it makes no call. It parks (`Flow::Sleep`) until `PeakHours::next_off_peak(now)`, which is the run's due time in the store (ADR 0060). Step event `off-peak:<turn>` says why. The wake runs the same turn and parks again if still in a peak.
- **Off-peak already:** it calls at once.
- The clock is the journaled one, so a replay computes the same wake.
- An `Interactive` call never waits (the floor). A ceiling below `Deferred` makes the call stream at once, with the usage note.
- A job that expired and is asked one level more immediate is made now, never held for off-peak.

With a client that serves both a tier and off-peak hours, `UrgencyPolicy::deferred_order` (`MODEL_URGENCY_DEFERRED_ORDER`) picks: `TierFirst` (default) makes one tier request and never parks; `OffPeakFirst` parks for the hours. Tests: `tests/off_peak.rs`.

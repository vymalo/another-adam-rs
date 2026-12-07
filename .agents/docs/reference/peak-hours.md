# Peak hours: the grammar and the rules

For the crate: [`adam-model`](../../../crates/adam-model/README.md). This is the row of its README that described the
peak hours in full, moved here so the README stays under the word cap.

| `PeakHours`, `PeakHoursError`, `OffPeakClient`, `MechanismSupport::peak_hours` | the deployment's peak hours (ADR 0098, slice D8), UTC and weekly, from a strict text form `Mon-Fri 01:00-04:00,06:00-10:00 UTC` (`PeakHours::parse`: rules joined by `;`, days `*`, `Mon` or `Mon-Fri` that may wrap the week, a window that ends before it starts spans midnight, hours covering the whole week refused; no holiday calendar, no hours built in). `PeakHours::next_off_peak(now)` is `None` when `now` is off-peak, else the end of the peak window (a pure function of `now`). `OffPeakClient::new(inner, hours)` wraps any client and adds `Mechanism::OffPeak` (carrying the hours) to what it serves, after the client's own mechanisms; every call goes to `inner` unchanged. Tests: `src/peak.rs` (grammar, refusals, week wrap, midnight, UTC-only) |

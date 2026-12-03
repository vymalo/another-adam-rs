//! A provider's peak hours, and a client that serves a deferred call by waiting for them to end
//! (ADR 0098, slice D8).
//!
//! Some providers charge less outside their busiest hours and have no batch API (DeepSeek's
//! off-peak rates are the example: **an example, never built in**). The hours are the deployment's
//! setting ([`PeakHours::parse`], `MODEL_PEAK_HOURS`); a client that has them declares
//! [`Mechanism::OffPeak`](crate::Mechanism::OffPeak) ([`OffPeakClient`]), and a run whose call
//! resolves to it parks until [`PeakHours::next_off_peak`] and then calls as it always does.
//!
//! # The grammar
//!
//! ```text
//! hours  = rules SP "UTC"
//! rules  = rule *( ";" rule )
//! rule   = days SP window *( "," window )
//! days   = "*" | day | day "-" day          ; Mon Tue Wed Thu Fri Sat Sun, any letter case
//! window = HH ":" MM "-" HH ":" MM           ; 00:00 to 24:00, two digits each
//! ```
//!
//! `Mon-Fri 01:00-04:00,06:00-10:00 UTC` is peak on the five weekdays between 01:00 and 04:00 and
//! between 06:00 and 10:00. A range of days may wrap the week (`Sat-Mon`). A window whose end is
//! before its start spans midnight and belongs to the day it starts on (`Fri 22:00-02:00` ends on
//! Saturday at 02:00). The end is not peak (`01:00-04:00` is off-peak at 04:00:00). The zone is UTC
//! and nothing else, so a daylight-saving change cannot move a window. There is **no holiday
//! calendar**: a day that a provider treats as off-peak for a public holiday is still peak here, so
//! the run waits longer, never calls at a price the deployment did not allow.

use std::sync::Arc;

use adam_core::time::Timestamp;
use async_trait::async_trait;
use futures::stream::BoxStream;

use crate::{
    InputModalities, Mechanism, MechanismSupport, ModelClient, ModelDelta, ModelError, ModelJobs,
    ModelProfile, ModelRequest, ModelResponse, Serves, Wire,
};

const DAY: i64 = 86_400;
const WEEK: i64 = 7 * DAY;
/// 1970-01-01 was a Thursday: with Monday as day 0 the epoch is day 3.
const EPOCH_DAY: i64 = 3;
const NAMES: [&str; 7] = ["mon", "tue", "wed", "thu", "fri", "sat", "sun"];

/// A deployment's peak hours (UTC, repeating weekly), parsed from a strict grammar (see the
/// module docs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PeakHours {
    /// The setting as written, trimmed and with its spaces collapsed: what a log shows.
    spec: String,
    /// Sorted, merged windows, in seconds from Monday 00:00 UTC, each `[start, end)` within the week.
    windows: Vec<(i64, i64)>,
}

/// A setting that is not [`PeakHours`], with the reason.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("{0}")]
pub struct PeakHoursError(String);

fn bad<T>(reason: impl Into<String>) -> Result<T, PeakHoursError> {
    Err(PeakHoursError(reason.into()))
}

impl PeakHours {
    /// Read a setting such as `Mon-Fri 01:00-04:00,06:00-10:00 UTC`.
    ///
    /// # Errors
    ///
    /// [`PeakHoursError`] for anything outside the grammar: another zone, a day or time that does
    /// not exist, an empty window, a missing part, or hours that cover the whole week (no off-peak
    /// time to wait for).
    pub fn parse(raw: &str) -> Result<Self, PeakHoursError> {
        let spec = raw.split_whitespace().collect::<Vec<_>>().join(" ");
        let Some((rules, zone)) = spec.rsplit_once(' ') else {
            return bad("peak hours are `<days> <hh:mm-hh:mm[,hh:mm-hh:mm]> UTC`");
        };
        if !zone.eq_ignore_ascii_case("utc") {
            return bad(format!("the zone must be `UTC`, not `{zone}`"));
        }
        let mut windows = Vec::new();
        for rule in rules.split(';') {
            let rule = rule.trim();
            let Some((days, times)) = rule.split_once(' ') else {
                return bad(format!("`{rule}` is not `<days> <hh:mm-hh:mm>`"));
            };
            let days = parse_days(days)?;
            for window in times.split(',') {
                let (start, end) = parse_window(window.trim())?;
                for &day in &days {
                    let from = i64::from(day) * DAY + start;
                    let to = from + (end - start).rem_euclid(DAY);
                    let to = if end == start + DAY { from + DAY } else { to };
                    if to <= WEEK {
                        windows.push((from, to));
                    } else {
                        windows.push((from, WEEK));
                        windows.push((0, to - WEEK));
                    }
                }
            }
        }
        windows.sort_unstable();
        let mut merged: Vec<(i64, i64)> = Vec::new();
        for (from, to) in windows {
            match merged.last_mut() {
                Some(last) if from <= last.1 => last.1 = last.1.max(to),
                _ => merged.push((from, to)),
            }
        }
        if merged.first() == Some(&(0, WEEK)) {
            return bad(
                "these peak hours cover the whole week: there is no off-peak time to wait for",
            );
        }
        Ok(Self {
            spec: spec.to_owned(),
            windows: merged,
        })
    }

    /// The setting as written (trimmed, spaces collapsed).
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.spec
    }

    /// Whether `now` is inside a peak window.
    #[must_use]
    pub fn is_peak(&self, now: Timestamp) -> bool {
        self.window_at(second_of_week(now)).is_some()
    }

    /// The start of the next off-peak time: `None` when `now` is already off-peak, else the first
    /// whole second after the peak window that holds `now` (the window's end). A pure function of
    /// `now`: a run passes its **journaled** clock, so a replay computes the same instant.
    #[must_use]
    pub fn next_off_peak(&self, now: Timestamp) -> Option<Timestamp> {
        let t = second_of_week(now);
        let (_, mut end) = self.window_at(t)?;
        // A window that ends with the week continues into one that begins with it.
        if end == WEEK
            && let Some(&(0, first_end)) = self.windows.first()
        {
            end = WEEK + first_end;
        }
        Timestamp::from_second(now.as_second() + (end - t)).ok()
    }

    fn window_at(&self, t: i64) -> Option<(i64, i64)> {
        self.windows
            .iter()
            .copied()
            .find(|&(from, to)| from <= t && t < to)
    }
}

impl std::fmt::Display for PeakHours {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.spec)
    }
}

fn second_of_week(at: Timestamp) -> i64 {
    (at.as_second() + EPOCH_DAY * DAY).rem_euclid(WEEK)
}

fn parse_days(raw: &str) -> Result<Vec<u8>, PeakHoursError> {
    if raw == "*" {
        return Ok((0..7).collect());
    }
    let day = |name: &str| {
        NAMES
            .iter()
            .position(|n| n.eq_ignore_ascii_case(name))
            .and_then(|i| u8::try_from(i).ok())
            .ok_or_else(|| PeakHoursError(format!("`{name}` is not a day (Mon to Sun, or `*`)")))
    };
    match raw.split_once('-') {
        None => Ok(vec![day(raw)?]),
        Some((from, to)) => {
            let (from, to) = (day(from)?, day(to)?);
            let mut days = vec![from];
            let mut at = from;
            while at != to {
                at = (at + 1) % 7;
                days.push(at);
            }
            Ok(days)
        }
    }
}

/// `HH:MM-HH:MM` as seconds into the day: `(start, end)`, where an end before the start spans
/// midnight and `24:00` is a day's end. Equal times are an empty window and refused.
fn parse_window(raw: &str) -> Result<(i64, i64), PeakHoursError> {
    let Some((from, to)) = raw.split_once('-') else {
        return bad(format!("`{raw}` is not `hh:mm-hh:mm`"));
    };
    let (from, to) = (clock(from)?, clock(to)?);
    if from == to || from == DAY {
        return bad(format!("`{raw}` is an empty window"));
    }
    Ok((from, to))
}

fn clock(raw: &str) -> Result<i64, PeakHoursError> {
    let digits = |s: &str| {
        (s.len() == 2 && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<i64>().ok())
            .flatten()
    };
    let parsed = raw
        .split_once(':')
        .and_then(|(h, m)| Some((digits(h)?, digits(m)?)));
    match parsed {
        Some((h, m)) if (h < 24 && m < 60) || (h == 24 && m == 0) => Ok(h * 3600 + m * 60),
        _ => bad(format!("`{raw}` is not a time from 00:00 to 24:00")),
    }
}

/// A client with the deployment's [`PeakHours`]: it serves [`Urgency::Deferred`](crate::Urgency::Deferred)
/// by [`Mechanism::OffPeak`] besides whatever the client it wraps serves (after it, so a
/// mechanism the wrapped client prefers wins within the level). Every call goes to the wrapped
/// client unchanged: the waiting is the run's ([`MechanismSupport::peak_hours`]).
///
/// The hours attach to the client, so to one gateway: a deployment that names them says they are
/// those of the upstream behind the gateway it configured.
pub struct OffPeakClient<C> {
    inner: C,
    hours: PeakHours,
}

impl<C> OffPeakClient<C> {
    /// `inner`, declaring [`Mechanism::OffPeak`] with `hours`.
    pub fn new(inner: C, hours: PeakHours) -> Self {
        Self { inner, hours }
    }
}

#[async_trait]
impl<C: ModelClient> ModelClient for OffPeakClient<C> {
    async fn complete(&self, req: ModelRequest) -> Result<ModelResponse, ModelError> {
        self.inner.complete(req).await
    }

    async fn stream(
        &self,
        req: ModelRequest,
    ) -> Result<BoxStream<'static, Result<ModelDelta, ModelError>>, ModelError> {
        self.inner.stream(req).await
    }

    fn wire(&self) -> Wire {
        self.inner.wire()
    }

    fn endpoint(&self) -> Option<&str> {
        self.inner.endpoint()
    }

    fn provider(&self) -> Option<&str> {
        self.inner.provider()
    }

    fn context_window(&self, model: &str) -> Option<u64> {
        self.inner.context_window(model)
    }

    fn input_modalities(&self, model: &str) -> InputModalities {
        self.inner.input_modalities(model)
    }

    fn profile(&self, model: &str) -> Option<&ModelProfile> {
        self.inner.profile(model)
    }

    fn serves(&self, model: &str) -> Serves {
        self.inner
            .serves(model)
            .and(MechanismSupport::new(Mechanism::OffPeak).with_peak_hours(self.hours.clone()))
    }

    fn jobs(&self) -> Option<&dyn ModelJobs> {
        self.inner.jobs()
    }
}

impl<C> std::fmt::Debug for OffPeakClient<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("OffPeakClient")
            .field("hours", &self.hours)
            .finish_non_exhaustive()
    }
}

/// The wrapper over a shared client, as the configuration builds it.
impl OffPeakClient<Arc<dyn ModelClient>> {
    /// `inner` shared, with `hours`.
    #[must_use]
    pub fn shared(inner: Arc<dyn ModelClient>, hours: PeakHours) -> Arc<dyn ModelClient> {
        Arc::new(Self::new(inner, hours))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MockModel, Urgency};

    const DEEPSEEK_LIKE: &str = "Mon-Fri 01:00-04:00,06:00-10:00 UTC";

    /// 2026-12-07 is a Monday.
    fn at(day: u32, h: u32, m: u32, s: u32) -> Timestamp {
        format!("2026-12-{day:02}T{h:02}:{m:02}:{s:02}Z")
            .parse()
            .expect("a timestamp")
    }

    fn hours(raw: &str) -> PeakHours {
        PeakHours::parse(raw).unwrap_or_else(|e| panic!("{raw}: {e}"))
    }

    #[test]
    fn valid_forms_parse() {
        for raw in [
            DEEPSEEK_LIKE,
            "mon-fri 01:00-04:00 utc",
            "  *   00:00-24:00;  ",
            "Sat-Mon 22:00-02:00 UTC",
            "Mon 01:00-02:00; Wed 03:00-04:00,05:00-06:00 UTC",
            "Fri 22:00-02:00 UTC",
        ] {
            // A trailing `;` or a full day is refused below; keep only what is valid here.
            if raw.contains("24:00;") {
                continue;
            }
            hours(raw);
        }
        assert_eq!(
            hours(" Mon-Fri   01:00-04:00  UTC ").as_str(),
            "Mon-Fri 01:00-04:00 UTC"
        );
    }

    #[test]
    fn anything_else_is_refused() {
        for raw in [
            "",
            "UTC",
            "Mon-Fri 01:00-04:00",
            "Mon-Fri 01:00-04:00 CET",
            "Mon-Fri 01:00-04:00 UTC+1",
            "Mon-Fri 1:00-04:00 UTC",
            "Mon-Fri 01:00-4:00 UTC",
            "Mon-Fri 01:60-04:00 UTC",
            "Mon-Fri 25:00-26:00 UTC",
            "Mon-Fri 24:30-02:00 UTC",
            "Mon-Fri 01:00-01:00 UTC",
            "Mon-Fri 24:00-02:00 UTC",
            "Mon-Fri 01:00-04:00, UTC",
            "Mon-Fri 01:00-04:00;; UTC",
            "Mon-Fri 01:00 UTC",
            "Funday 01:00-04:00 UTC",
            "Mon,Wed 01:00-04:00 UTC",
            "Monday 01:00-04:00 UTC",
            "Mon- 01:00-04:00 UTC",
            "Mon-Fri-Sun 01:00-04:00 UTC",
            "01:00-04:00 UTC",
            "Mon-Fri 01:00-04:00 UTC extra",
            "Mon-Fri 01:00:00-04:00 UTC",
            "Mon-Fri +1:00-04:00 UTC",
        ] {
            assert!(PeakHours::parse(raw).is_err(), "{raw:?} must be refused");
        }
    }

    #[test]
    fn hours_that_cover_the_whole_week_are_refused() {
        for raw in [
            "* 00:00-24:00 UTC",
            "Mon-Sun 00:00-24:00 UTC",
            "Mon-Fri 00:00-24:00; Sat-Sun 00:00-24:00 UTC",
            "* 12:00-12:30; * 12:30-12:00 UTC",
        ] {
            let error = PeakHours::parse(raw).expect_err(raw);
            assert!(error.to_string().contains("whole week"), "{raw}: {error}");
        }
    }

    #[test]
    fn a_weekday_window_is_peak_inside_and_off_peak_outside_and_on_weekends() {
        let h = hours(DEEPSEEK_LIKE);
        assert!(h.is_peak(at(7, 1, 0, 0)), "a start is peak");
        assert!(h.is_peak(at(7, 3, 59, 59)));
        assert!(!h.is_peak(at(7, 4, 0, 0)), "an end is not");
        assert!(!h.is_peak(at(7, 5, 0, 0)));
        assert!(h.is_peak(at(7, 6, 0, 0)));
        assert!(!h.is_peak(at(7, 10, 0, 0)));
        assert!(h.is_peak(at(11, 9, 59, 59)), "Friday");
        assert!(!h.is_peak(at(12, 2, 0, 0)), "Saturday");
        assert!(!h.is_peak(at(13, 7, 0, 0)), "Sunday");
    }

    #[test]
    fn inside_peak_the_next_window_start_is_the_end_of_the_window_and_outside_it_is_none() {
        let h = hours(DEEPSEEK_LIKE);
        assert_eq!(h.next_off_peak(at(7, 2, 30, 15)), Some(at(7, 4, 0, 0)));
        assert_eq!(h.next_off_peak(at(7, 1, 0, 0)), Some(at(7, 4, 0, 0)));
        assert_eq!(h.next_off_peak(at(7, 9, 59, 59)), Some(at(7, 10, 0, 0)));
        assert_eq!(h.next_off_peak(at(7, 4, 0, 0)), None, "the end is off-peak");
        assert_eq!(h.next_off_peak(at(7, 12, 0, 0)), None);
        assert_eq!(h.next_off_peak(at(13, 7, 0, 0)), None);
        // Sub-second `now` inside the last second of a window waits for the boundary.
        let late = Timestamp::from_millisecond(at(7, 3, 59, 59).as_millisecond() + 900)
            .expect("a timestamp");
        assert_eq!(h.next_off_peak(late), Some(at(7, 4, 0, 0)));
    }

    #[test]
    fn a_window_spanning_midnight_ends_the_next_day() {
        let h = hours("Mon-Thu 22:00-02:00 UTC");
        assert!(h.is_peak(at(7, 23, 0, 0)));
        assert!(
            h.is_peak(at(8, 1, 59, 59)),
            "Tuesday 01:59 is the Monday window"
        );
        assert!(!h.is_peak(at(8, 2, 0, 0)));
        assert_eq!(h.next_off_peak(at(7, 23, 0, 0)), Some(at(8, 2, 0, 0)));
        assert_eq!(h.next_off_peak(at(8, 0, 30, 0)), Some(at(8, 2, 0, 0)));
        // Thursday night ends Friday 02:00; Friday night is not in the days.
        assert_eq!(h.next_off_peak(at(10, 23, 0, 0)), Some(at(11, 2, 0, 0)));
        assert_eq!(h.next_off_peak(at(11, 23, 0, 0)), None);
    }

    #[test]
    fn a_window_wraps_the_week() {
        // Sunday night into Monday morning: the window crosses the end of the week.
        let h = hours("Sun 22:00-02:00 UTC");
        assert!(h.is_peak(at(13, 23, 0, 0)));
        assert!(
            h.is_peak(at(14, 1, 0, 0)),
            "Monday 01:00 is the Sunday window"
        );
        assert_eq!(h.next_off_peak(at(13, 22, 0, 0)), Some(at(14, 2, 0, 0)));
        assert_eq!(h.next_off_peak(at(14, 0, 0, 0)), Some(at(14, 2, 0, 0)));
        assert_eq!(h.next_off_peak(at(14, 2, 0, 0)), None);
        // A range of days that wraps.
        let h = hours("Sat-Mon 08:00-09:00 UTC");
        assert!(h.is_peak(at(12, 8, 30, 0)));
        assert!(h.is_peak(at(13, 8, 30, 0)));
        assert!(h.is_peak(at(14, 8, 30, 0)));
        assert!(!h.is_peak(at(15, 8, 30, 0)), "Tuesday");
    }

    #[test]
    fn adjacent_and_overlapping_windows_are_one_peak() {
        let h = hours("Mon 01:00-03:00,03:00-05:00,04:00-06:00 UTC");
        assert_eq!(h.next_off_peak(at(7, 1, 30, 0)), Some(at(7, 6, 0, 0)));
        // Peak up to midnight and from midnight: one wait to the later end.
        let h = hours("Mon 20:00-24:00; Tue 00:00-02:00 UTC");
        assert_eq!(h.next_off_peak(at(7, 21, 0, 0)), Some(at(8, 2, 0, 0)));
    }

    /// The zone is UTC only, so a daylight-saving change cannot move a window: the instants
    /// around a European and a US change are as any other.
    #[test]
    fn utc_only_means_no_daylight_saving_shift() {
        let h = hours("* 01:00-02:00 UTC");
        for (y, m, d) in [(2026, 3, 29), (2026, 10, 25), (2026, 3, 8), (2026, 11, 1)] {
            let t = |hh| -> Timestamp {
                format!("{y}-{m:02}-{d:02}T{hh:02}:30:00Z")
                    .parse()
                    .expect("a timestamp")
            };
            assert_eq!(
                h.next_off_peak(t(1)),
                Some(
                    format!("{y}-{m:02}-{d:02}T02:00:00Z")
                        .parse()
                        .expect("a timestamp")
                )
            );
            assert_eq!(h.next_off_peak(t(2)), None);
        }
    }

    #[test]
    fn the_client_declares_off_peak_with_its_hours_and_forwards_the_rest() {
        let plain = MockModel::new();
        assert!(
            !plain.serves("m").serves(Urgency::Deferred),
            "no hours: nothing is declared"
        );
        let client = OffPeakClient::new(MockModel::new(), hours(DEEPSEEK_LIKE));
        let serves = client.serves("m");
        assert!(serves.serves(Urgency::Interactive));
        let deferred: Vec<_> = serves.at(Urgency::Deferred).collect();
        assert_eq!(deferred.len(), 1);
        assert_eq!(deferred[0].mechanism, Mechanism::OffPeak);
        assert_eq!(deferred[0].peak_hours.as_ref(), Some(&hours(DEEPSEEK_LIKE)));
        assert!(client.jobs().is_none());
    }
}

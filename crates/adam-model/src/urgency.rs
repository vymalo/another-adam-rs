//! How urgent a model call is, what a client can serve, and the pure choice between them
//! (ADR 0098, slice D1).
//!
//! A person chatting is waiting, so their turn streams ([`Urgency::Interactive`]). Work nobody
//! waits on may be served more cheaply if it can wait ([`Urgency::Deferred`], [`Urgency::Bulk`]).
//! A client says what it can do ([`Serves`], declared by [`ModelClient::serves`](crate::ModelClient::serves)),
//! the deployment says what it allows ([`UrgencyPolicy`]), and [`resolve`] picks the mechanism.
//! Nothing here calls a provider: the mechanisms themselves are later slices.

use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::{ModelError, Wire};

/// How long a call may wait for its answer. Ordered from the most immediate to the laziest, so
/// `Interactive < Deferred < Bulk`.
///
/// Closed on purpose (rule 3 of the repository): a fourth level must fail to compile in every
/// host that matches on it, so no `match` over it has a `_` arm.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Urgency {
    /// Someone waits: the answer streams. Today's behaviour and the default.
    #[default]
    Interactive,
    /// Minutes to hours, one request, no file: a background window, a flex or spot tier, waiting
    /// for off-peak hours.
    Deferred,
    /// Up to a day: the run parks until polling sees the result (a provider's batch).
    Bulk,
}

impl Urgency {
    /// Every level, most immediate first.
    pub const ALL: [Self; 3] = [Self::Interactive, Self::Deferred, Self::Bulk];

    /// The word a setting and a log spell it with: `interactive`, `deferred` or `bulk`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Interactive => "interactive",
            Self::Deferred => "deferred",
            Self::Bulk => "bulk",
        }
    }

    /// Read a word of a setting, in any letter case; `None` for anything else.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "interactive" => Some(Self::Interactive),
            "deferred" => Some(Self::Deferred),
            "bulk" => Some(Self::Bulk),
            _ => None,
        }
    }

    /// The next level that waits less, `None` for [`Interactive`](Self::Interactive).
    #[must_use]
    pub const fn more_immediate(self) -> Option<Self> {
        match self {
            Self::Interactive => None,
            Self::Deferred => Some(Self::Interactive),
            Self::Bulk => Some(Self::Deferred),
        }
    }
}

impl std::fmt::Display for Urgency {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How a provider serves a call at an [`Urgency`]. Closed on purpose, like [`Urgency`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Mechanism {
    /// The stream ([`Urgency::Interactive`]).
    Stream,
    /// One request with a completion window, answered later (OpenAI background `2h` or `8h`)
    /// ([`Urgency::Deferred`]).
    Background,
    /// One request on a cheaper service tier that may wait for capacity (flex, spot)
    /// ([`Urgency::Deferred`]).
    Tier,
    /// One request held for the provider's off-peak hours ([`Urgency::Deferred`]).
    OffPeak,
    /// A provider's batch: a file or inline lines, polled ([`Urgency::Bulk`]).
    Batch,
}

impl Mechanism {
    /// The urgency this mechanism serves.
    #[must_use]
    pub const fn urgency(self) -> Urgency {
        match self {
            Self::Stream => Urgency::Interactive,
            Self::Background | Self::Tier | Self::OffPeak => Urgency::Deferred,
            Self::Batch => Urgency::Bulk,
        }
    }

    /// The word a log and a report spell it with.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stream => "stream",
            Self::Background => "background",
            Self::Tier => "tier",
            Self::OffPeak => "off_peak",
            Self::Batch => "batch",
        }
    }
}

impl std::fmt::Display for Mechanism {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether a mechanism leaves the request or its answer with the provider (ADR 0098, decision 8).
/// Closed on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Retention {
    /// Nothing is kept beyond the call. What a stream does.
    #[default]
    None,
    /// Kept for a time the provider does not state, even with `store: false` (OpenAI background).
    Temporary,
    /// Kept for this many days (OpenAI Batch output, 30; Together, 7).
    Days(u32),
}

impl Retention {
    /// Whether the provider keeps anything.
    #[must_use]
    pub const fn keeps(self) -> bool {
        match self {
            Self::None => false,
            Self::Temporary | Self::Days(_) => true,
        }
    }
}

/// What a client can do with one [`Mechanism`], with its limits. Build one with
/// [`MechanismSupport::new`] and the `with_*` methods; a later limit is not a breaking change.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct MechanismSupport {
    /// The mechanism.
    pub mechanism: Mechanism,
    /// The longest the provider takes (24 h for a batch), `None` for a stream.
    pub window: Option<Duration>,
    /// The most requests of one job, when the provider caps it.
    pub max_requests: Option<u64>,
    /// The most bytes of one job, when the provider caps it.
    pub max_bytes: Option<u64>,
    /// The wires (endpoints) the mechanism works on; **empty means every wire** (DeepInfra's
    /// batch has no `/v1/responses`, so it lists the others).
    pub wires: Vec<Wire>,
    /// Whether the provider keeps data, and for how long.
    pub retention: Retention,
    /// Whether a job can be found again by the key the client gave it (a lost answer to the
    /// submit is then not a duplicate job).
    pub lookup_by_key: bool,
    /// For [`Mechanism::OffPeak`]: the peak hours the call waits out (ADR 0098, slice D8). `None`
    /// for every other mechanism, and for an off-peak declaration with no hours, which waits for
    /// nothing.
    pub peak_hours: Option<crate::PeakHours>,
}

impl MechanismSupport {
    /// `mechanism` with no limit, on every wire, keeping nothing, with no lookup by key.
    #[must_use]
    pub fn new(mechanism: Mechanism) -> Self {
        Self {
            mechanism,
            window: None,
            max_requests: None,
            max_bytes: None,
            wires: Vec::new(),
            retention: Retention::None,
            lookup_by_key: false,
            peak_hours: None,
        }
    }

    /// With the peak hours an off-peak call waits out.
    #[must_use]
    pub fn with_peak_hours(mut self, hours: crate::PeakHours) -> Self {
        self.peak_hours = Some(hours);
        self
    }

    /// With the provider's completion window.
    #[must_use]
    pub fn with_window(mut self, window: Duration) -> Self {
        self.window = Some(window);
        self
    }

    /// With the provider's cap on requests per job.
    #[must_use]
    pub fn with_max_requests(mut self, max: u64) -> Self {
        self.max_requests = Some(max);
        self
    }

    /// With the provider's cap on bytes per job.
    #[must_use]
    pub fn with_max_bytes(mut self, max: u64) -> Self {
        self.max_bytes = Some(max);
        self
    }

    /// Working only on these wires.
    #[must_use]
    pub fn on_wires(mut self, wires: impl IntoIterator<Item = Wire>) -> Self {
        self.wires = wires.into_iter().collect();
        self
    }

    /// With what the provider keeps.
    #[must_use]
    pub fn retaining(mut self, retention: Retention) -> Self {
        self.retention = retention;
        self
    }

    /// With a lookup of a job by its key.
    #[must_use]
    pub fn found_by_key(mut self) -> Self {
        self.lookup_by_key = true;
        self
    }

    /// Whether the mechanism works on `wire`.
    #[must_use]
    pub fn serves_wire(&self, wire: Wire) -> bool {
        self.wires.is_empty() || self.wires.contains(&wire)
    }
}

/// What a client can serve for a model: its mechanisms, in the order the client prefers them
/// within one urgency. The default serves [`Urgency::Interactive`] only, by the stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Serves {
    supports: Vec<MechanismSupport>,
}

impl Default for Serves {
    fn default() -> Self {
        Self::interactive_only()
    }
}

impl Serves {
    /// The stream and nothing else.
    #[must_use]
    pub fn interactive_only() -> Self {
        Self {
            supports: vec![MechanismSupport::new(Mechanism::Stream)],
        }
    }

    /// Exactly these mechanisms (none serves nothing: [`resolve`] then refuses every call).
    #[must_use]
    pub fn only(supports: impl IntoIterator<Item = MechanismSupport>) -> Self {
        Self {
            supports: supports.into_iter().collect(),
        }
    }

    /// This set with one more mechanism, after the others of its urgency.
    #[must_use]
    pub fn and(mut self, support: MechanismSupport) -> Self {
        self.supports.push(support);
        self
    }

    /// Every mechanism, in the client's order.
    #[must_use]
    pub fn all(&self) -> &[MechanismSupport] {
        &self.supports
    }

    /// The mechanisms that serve `urgency`, in the client's order.
    pub fn at(&self, urgency: Urgency) -> impl Iterator<Item = &MechanismSupport> {
        self.supports
            .iter()
            .filter(move |s| s.mechanism.urgency() == urgency)
    }

    /// Whether any mechanism serves `urgency`.
    #[must_use]
    pub fn serves(&self, urgency: Urgency) -> bool {
        self.at(urgency).next().is_some()
    }
}

/// What a call does when its client cannot serve the urgency it asked for
/// (`MODEL_URGENCY_FALLBACK`). Closed on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum Fallback {
    /// Run at the nearest more immediate level that is served, and say so. The default.
    #[default]
    Nearest,
    /// Refuse the call with class [`ErrorClass::Unsupported`](crate::ErrorClass::Unsupported).
    Fail,
}

impl Fallback {
    /// The word a setting spells it with: `nearest` or `fail`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Nearest => "nearest",
            Self::Fail => "fail",
        }
    }

    /// Read a word of `MODEL_URGENCY_FALLBACK`, in any letter case.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "nearest" => Some(Self::Nearest),
            "fail" => Some(Self::Fail),
            _ => None,
        }
    }
}

/// Which of the two mechanisms that serve a [`Deferred`](Urgency::Deferred) call by waiting is
/// tried first when a client declares both (`MODEL_URGENCY_DEFERRED_ORDER`; ADR 0098): a service
/// tier ([`Mechanism::Tier`], one cheaper request) or off-peak hours ([`Mechanism::OffPeak`], the
/// run parks until they end). Only that pair is ordered; every other mechanism keeps the client's
/// own order. Closed on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum DeferredOrder {
    /// The tier is tried before off-peak hours, so the run never parks while the tier serves it.
    /// The default.
    #[default]
    TierFirst,
    /// Off-peak hours are tried before the tier: a call inside the peak hours parks for them.
    OffPeakFirst,
}

impl DeferredOrder {
    /// The word a setting spells it with: `tier-first` or `off-peak-first`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TierFirst => "tier-first",
            Self::OffPeakFirst => "off-peak-first",
        }
    }

    /// Read a word of `MODEL_URGENCY_DEFERRED_ORDER`, in any letter case.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "tier-first" => Some(Self::TierFirst),
            "off-peak-first" => Some(Self::OffPeakFirst),
            _ => None,
        }
    }

    /// The mechanism of the pair that goes first.
    const fn first(self) -> Mechanism {
        match self {
            Self::TierFirst => Mechanism::Tier,
            Self::OffPeakFirst => Mechanism::OffPeak,
        }
    }

    /// The mechanism of the pair that goes second.
    const fn second(self) -> Mechanism {
        match self {
            Self::TierFirst => Mechanism::OffPeak,
            Self::OffPeakFirst => Mechanism::Tier,
        }
    }
}

/// Whether a mechanism that keeps data at the provider may be chosen (`MODEL_URGENCY_RETENTION`).
/// Closed on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum RetentionPolicy {
    /// Any mechanism, with what it keeps. The default.
    #[default]
    Allow,
    /// Never one that keeps anything ([`Retention::keeps`]).
    Forbid,
}

impl RetentionPolicy {
    /// The word a setting spells it with: `allow` or `forbid`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Allow => "allow",
            Self::Forbid => "forbid",
        }
    }

    /// Read a word of `MODEL_URGENCY_RETENTION`, in any letter case.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "allow" => Some(Self::Allow),
            "forbid" => Some(Self::Forbid),
            _ => None,
        }
    }

    const fn allows(self, retention: Retention) -> bool {
        match self {
            Self::Allow => true,
            Self::Forbid => !retention.keeps(),
        }
    }
}

/// What the deployment allows. The default asks nothing of a call: no ceiling, the nearest level
/// that is served, any retention.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UrgencyPolicy {
    /// The laziest urgency the deployment allows (`MODEL_URGENCY_CEILING`): a call that asks for
    /// more waiting runs at this level. [`Urgency::Bulk`], the default, is no ceiling;
    /// [`Urgency::Interactive`] is no waiting anywhere.
    pub ceiling: Urgency,
    /// What to do when the client cannot serve the level (`MODEL_URGENCY_FALLBACK`).
    pub fallback: Fallback,
    /// Whether a mechanism that keeps data may be chosen (`MODEL_URGENCY_RETENTION`).
    pub retention: RetentionPolicy,
    /// The most a run waits on one provider job (`MODEL_JOB_MAX_WAIT`), measured from the job's
    /// journaled first park. Past it the job is cancelled and the call is made again one level more
    /// immediate. `None`, the default, is the mechanism's own window
    /// ([`MechanismSupport::window`]): 24 hours for a batch.
    pub job_max_wait: Option<Duration>,
    /// Which of the tier and off-peak hours a deferred call tries first when the client serves both
    /// (`MODEL_URGENCY_DEFERRED_ORDER`). [`DeferredOrder::TierFirst`], the default, is the order
    /// the clients declare today.
    pub deferred_order: DeferredOrder,
}

impl Default for UrgencyPolicy {
    fn default() -> Self {
        Self {
            ceiling: Urgency::Bulk,
            fallback: Fallback::Nearest,
            retention: RetentionPolicy::Allow,
            job_max_wait: None,
            deferred_order: DeferredOrder::TierFirst,
        }
    }
}

impl UrgencyPolicy {
    /// The most a run waits on a job of a mechanism whose window is `window`: the setting
    /// ([`job_max_wait`](Self::job_max_wait)) when there is one, else the window, else no cap.
    #[must_use]
    pub fn job_cap(&self, window: Option<Duration>) -> Option<Duration> {
        self.job_max_wait.or(window)
    }
}

/// Why a call runs at a more immediate level than it asked. Closed on purpose.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Downgrade {
    /// The deployment's ceiling is below the level asked.
    Ceiling,
    /// The client does not serve the level.
    NotServed,
    /// The client serves the level only by a mechanism that keeps data, and the deployment
    /// forbids that.
    Retention,
    /// The client serves the level by a service tier (flex, spot) that had no capacity within its
    /// retry budget, so the call was made again without the tier (ADR 0098 slice D7). Said by the
    /// client that made the call, never by [`resolve`], which is pure.
    NoCapacity,
}

impl Downgrade {
    /// The word a log and a report spell it with.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ceiling => "ceiling",
            Self::NotServed => "not_served",
            Self::Retention => "retention",
            Self::NoCapacity => "no_capacity",
        }
    }
}

/// The note a call's usage report carries when it ran more immediately, so dearer, than it asked
/// (`served` beside `asked`, ADR 0098 decision 4). Absent when it ran as asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct UrgencyNote {
    /// What the call asked for.
    pub asked: Urgency,
    /// What it got.
    pub served: Urgency,
    /// How it was served.
    pub mechanism: Mechanism,
    /// Why it was not served as asked.
    pub cause: Downgrade,
}

impl UrgencyNote {
    /// Write the log line of a call that ran dearer than it asked (a `warn` of target
    /// `adam_model::urgency`). [`Resolution::log`] writes it for a resolution; a client that falls
    /// back by itself (a tier with no capacity) writes it for its own note.
    pub fn log(&self) {
        tracing::warn!(
            target: "adam_model::urgency",
            asked = %self.asked,
            served = %self.served,
            mechanism = %self.mechanism,
            cause = self.cause.as_str(),
            "model call runs more immediately, so dearer, than asked"
        );
    }
}

/// The mechanism [`resolve`] chose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolution {
    /// What the call asked for.
    pub asked: Urgency,
    /// What it will get; never lazier than [`asked`](Self::asked).
    pub served: Urgency,
    /// The mechanism and its limits.
    pub support: MechanismSupport,
    /// Why `served` is more immediate than `asked`; `None` when they are the same.
    pub cause: Option<Downgrade>,
}

impl Resolution {
    /// The mechanism chosen.
    #[must_use]
    pub fn mechanism(&self) -> Mechanism {
        self.support.mechanism
    }

    /// The note for the usage report: `Some` only when the call runs more immediately than asked.
    #[must_use]
    pub fn note(&self) -> Option<UrgencyNote> {
        self.cause.map(|cause| UrgencyNote {
            asked: self.asked,
            served: self.served,
            mechanism: self.support.mechanism,
            cause,
        })
    }

    /// Write the log line of a call that runs dearer than it asked (a `warn` of target
    /// `adam_model::urgency`); nothing when it runs as asked. [`resolve`] is pure, so the caller
    /// that acts on a resolution calls this once.
    pub fn log(&self) {
        if let Some(note) = self.note() {
            note.log();
        }
    }
}

/// The first of `allowed` in the client's order, except that the tier and off-peak hours are
/// ordered by `order`: when both are there, the one `order` puts first is taken.
fn pick<'a>(
    allowed: &[&'a MechanismSupport],
    order: DeferredOrder,
) -> Option<&'a MechanismSupport> {
    let first = allowed.first().copied()?;
    if first.mechanism == order.second()
        && let Some(better) = allowed.iter().find(|s| s.mechanism == order.first())
    {
        return Some(better);
    }
    Some(first)
}

/// Choose how a call of urgency `asked` is served by a client that `serves`, under `policy`.
///
/// Pure. The level is `asked` capped by the policy's ceiling. If the client serves it (by a
/// mechanism the retention policy allows), the first such mechanism in the client's order is
/// chosen (the tier and off-peak hours, when both are served, by [`UrgencyPolicy::deferred_order`]). Otherwise, with [`Fallback::Nearest`], the call runs at the nearest more immediate level
/// that is served: **never at a lazier level than asked**. With [`Fallback::Fail`], or when no
/// level is served, the call is refused with class
/// [`ErrorClass::Unsupported`](crate::ErrorClass::Unsupported).
///
/// The ceiling is a cap and not a lack of support, so `Fail` does not refuse a call the ceiling
/// lowered.
///
/// # Errors
///
/// [`ModelError::Unsupported`], as above.
pub fn resolve(
    asked: Urgency,
    serves: &Serves,
    policy: &UrgencyPolicy,
) -> Result<Resolution, ModelError> {
    let target = asked.min(policy.ceiling);
    let mut level = target;
    let mut blocked_by_retention = false;
    loop {
        let mut here = serves.at(level).peekable();
        let had_any = here.peek().is_some();
        let allowed: Vec<&MechanismSupport> = here
            .filter(|s| policy.retention.allows(s.retention))
            .collect();
        if let Some(support) = pick(&allowed, policy.deferred_order) {
            let cause = if level < target {
                Some(if blocked_by_retention {
                    Downgrade::Retention
                } else {
                    Downgrade::NotServed
                })
            } else if target < asked {
                Some(Downgrade::Ceiling)
            } else {
                None
            };
            if level < target && policy.fallback == Fallback::Fail {
                break;
            }
            return Ok(Resolution {
                asked,
                served: level,
                support: support.clone(),
                cause,
            });
        }
        blocked_by_retention |= had_any;
        match level.more_immediate() {
            Some(next) => level = next,
            None => break,
        }
    }
    Err(ModelError::unsupported(format!(
        "no mechanism serves a {asked} model call{}{}",
        if target < asked {
            format!(" (the ceiling is {target})")
        } else {
            String::new()
        },
        if blocked_by_retention {
            "; the ones that exist keep data at the provider, which MODEL_URGENCY_RETENTION=forbid refuses"
        } else {
            ""
        },
    )))
}

#[cfg(test)]
mod tests {
    use adam_cell::Cell;
    use proptest::prelude::*;
    use std::sync::Arc;
    use tracing_subscriber::fmt::MakeWriter;

    use super::*;
    use crate::{Classify, ErrorClass};

    fn background() -> MechanismSupport {
        MechanismSupport::new(Mechanism::Background)
            .with_window(Duration::from_secs(2 * 3600))
            .retaining(Retention::Temporary)
    }
    fn tier() -> MechanismSupport {
        MechanismSupport::new(Mechanism::Tier)
    }
    fn batch() -> MechanismSupport {
        MechanismSupport::new(Mechanism::Batch)
            .with_window(Duration::from_secs(24 * 3600))
            .retaining(Retention::Days(30))
    }

    /// Every set of mechanisms a client may declare, named.
    fn serves_table() -> Vec<(&'static str, Serves)> {
        vec![
            ("nothing", Serves::only([])),
            ("default", Serves::default()),
            ("deferred only", Serves::only([background()])),
            ("bulk only", Serves::only([batch()])),
            ("no stream", Serves::only([background(), batch()])),
            (
                "everything",
                Serves::default().and(background()).and(tier()).and(batch()),
            ),
            ("no deferred", Serves::default().and(batch())),
            (
                "tier first",
                Serves::default().and(tier()).and(background()),
            ),
        ]
    }

    /// The laziest level a set serves at or below `asked` (the oracle of the table).
    fn expect(asked: Urgency, serves: &Serves) -> Option<Urgency> {
        Urgency::ALL
            .into_iter()
            .rev()
            .filter(|l| *l <= asked)
            .find(|l| serves.serves(*l))
    }

    #[test]
    fn every_urgency_against_every_serves_under_the_default_policy() {
        for (name, serves) in serves_table() {
            for asked in Urgency::ALL {
                let got = resolve(asked, &serves, &UrgencyPolicy::default());
                match expect(asked, &serves) {
                    Some(level) => {
                        let got = got.unwrap_or_else(|e| panic!("{name} {asked}: {e}"));
                        assert_eq!(got.served, level, "{name} {asked}");
                        assert_eq!(got.asked, asked);
                        assert_eq!(got.mechanism().urgency(), level, "{name} {asked}");
                        assert_eq!(got.cause.is_some(), level < asked, "{name} {asked}");
                        assert_eq!(got.cause, (level < asked).then_some(Downgrade::NotServed));
                        assert_eq!(got.note().is_some(), level < asked);
                    }
                    None => {
                        let err = got.expect_err(&format!("{name} {asked} serves nothing"));
                        assert_eq!(err.class(), ErrorClass::Unsupported, "{name} {asked}");
                    }
                }
            }
        }
    }

    #[test]
    fn fail_refuses_what_is_not_served_with_class_unsupported_and_serves_what_is() {
        let policy = UrgencyPolicy {
            fallback: Fallback::Fail,
            ..UrgencyPolicy::default()
        };
        for (name, serves) in serves_table() {
            for asked in Urgency::ALL {
                let got = resolve(asked, &serves, &policy);
                if serves.serves(asked) {
                    let got = got.unwrap_or_else(|e| panic!("{name} {asked}: {e}"));
                    assert_eq!(got.served, asked, "{name} {asked}");
                    assert_eq!(got.cause, None);
                } else {
                    let err = got.expect_err(&format!("{name} {asked}"));
                    assert_eq!(err.class(), ErrorClass::Unsupported, "{name} {asked}");
                    assert!(!err.class().is_retryable());
                    assert!(err.to_string().contains(asked.as_str()), "{err}");
                }
            }
        }
    }

    #[test]
    fn the_ceiling_caps_the_level_and_fail_does_not_refuse_a_capped_call() {
        let all = Serves::default().and(background()).and(batch());
        for fallback in [Fallback::Nearest, Fallback::Fail] {
            for ceiling in Urgency::ALL {
                for asked in Urgency::ALL {
                    let policy = UrgencyPolicy {
                        ceiling,
                        fallback,
                        ..UrgencyPolicy::default()
                    };
                    let got = resolve(asked, &all, &policy).unwrap();
                    assert_eq!(got.served, asked.min(ceiling), "{ceiling} {asked}");
                    assert_eq!(
                        got.cause,
                        (ceiling < asked).then_some(Downgrade::Ceiling),
                        "{ceiling} {asked}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_call_is_never_served_lazier_than_asked_and_the_first_mechanism_of_a_level_wins() {
        let got = resolve(
            Urgency::Deferred,
            &Serves::default().and(tier()).and(background()).and(batch()),
            &UrgencyPolicy::default(),
        )
        .unwrap();
        assert_eq!(got.mechanism(), Mechanism::Tier, "the client's own order");
        // Bulk is served, Deferred is asked: it never goes lazier.
        let got = resolve(
            Urgency::Deferred,
            &Serves::default().and(batch()),
            &UrgencyPolicy::default(),
        )
        .unwrap();
        assert_eq!(got.served, Urgency::Interactive);
        assert_eq!(got.cause, Some(Downgrade::NotServed));
    }

    fn off_peak() -> MechanismSupport {
        MechanismSupport::new(Mechanism::OffPeak)
            .with_peak_hours(crate::PeakHours::parse("* 01:00-04:00 UTC").unwrap())
    }

    fn deferred_with(order: DeferredOrder, serves: &Serves) -> Mechanism {
        let policy = UrgencyPolicy {
            deferred_order: order,
            ..UrgencyPolicy::default()
        };
        resolve(Urgency::Deferred, serves, &policy)
            .unwrap()
            .mechanism()
    }

    /// The order of the two waiting mechanisms is the deployment's: the default is today's (the
    /// tier, which the client declares before off-peak hours), and `OffPeakFirst` puts the hours
    /// first, whichever order the client declared them in.
    #[test]
    fn the_deployment_orders_the_tier_and_off_peak_hours() {
        let tier_declared_first = Serves::default().and(tier()).and(off_peak());
        let off_peak_declared_first = Serves::default().and(off_peak()).and(tier());
        for serves in [&tier_declared_first, &off_peak_declared_first] {
            assert_eq!(
                deferred_with(DeferredOrder::TierFirst, serves),
                Mechanism::Tier
            );
            assert_eq!(
                deferred_with(DeferredOrder::OffPeakFirst, serves),
                Mechanism::OffPeak
            );
        }
        assert_eq!(DeferredOrder::default(), DeferredOrder::TierFirst);
        assert_eq!(
            UrgencyPolicy::default().deferred_order,
            DeferredOrder::TierFirst
        );
        // The support that is chosen carries its hours.
        let policy = UrgencyPolicy {
            deferred_order: DeferredOrder::OffPeakFirst,
            ..UrgencyPolicy::default()
        };
        let got = resolve(Urgency::Deferred, &tier_declared_first, &policy).unwrap();
        assert!(got.support.peak_hours.is_some());
        assert_eq!(got.cause, None);
    }

    /// With only one of the two served the order is irrelevant; neither is invented.
    #[test]
    fn the_order_changes_nothing_when_only_one_of_the_two_is_served() {
        for order in [DeferredOrder::TierFirst, DeferredOrder::OffPeakFirst] {
            assert_eq!(
                deferred_with(order, &Serves::default().and(tier())),
                Mechanism::Tier
            );
            assert_eq!(
                deferred_with(order, &Serves::default().and(off_peak())),
                Mechanism::OffPeak
            );
            assert_eq!(
                deferred_with(order, &Serves::default().and(background()).and(tier())),
                Mechanism::Background,
                "the others keep the client's order"
            );
            // Neither served: the call runs at the nearest level, as before.
            let got = resolve(
                Urgency::Deferred,
                &Serves::default(),
                &UrgencyPolicy {
                    deferred_order: order,
                    ..UrgencyPolicy::default()
                },
            )
            .unwrap();
            assert_eq!(got.mechanism(), Mechanism::Stream);
        }
    }

    #[test]
    fn the_order_words_are_the_two_and_nothing_else() {
        for order in [DeferredOrder::TierFirst, DeferredOrder::OffPeakFirst] {
            assert_eq!(DeferredOrder::parse(order.as_str()), Some(order));
            assert_eq!(
                DeferredOrder::parse(&format!(" {} ", order.as_str().to_uppercase())),
                Some(order)
            );
        }
        for bad in ["", "tier", "off-peak", "offpeak-first", "first"] {
            assert_eq!(DeferredOrder::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn forbidding_retention_skips_the_mechanisms_that_keep_data() {
        let policy = UrgencyPolicy {
            retention: RetentionPolicy::Forbid,
            ..UrgencyPolicy::default()
        };
        let all = Serves::default().and(background()).and(tier()).and(batch());
        // Bulk keeps 30 days, so a bulk call drops to the tier, which keeps nothing.
        let got = resolve(Urgency::Bulk, &all, &policy).unwrap();
        assert_eq!(got.mechanism(), Mechanism::Tier);
        assert_eq!(got.cause, Some(Downgrade::Retention));
        // Background keeps data and so does batch: the stream is what is left.
        let keeping = Serves::default().and(background()).and(batch());
        let got = resolve(Urgency::Bulk, &keeping, &policy).unwrap();
        assert_eq!(got.mechanism(), Mechanism::Stream);
        assert_eq!(got.cause, Some(Downgrade::Retention));
        // Allowed (the default), the same call is served as asked.
        let got = resolve(Urgency::Bulk, &keeping, &UrgencyPolicy::default()).unwrap();
        assert_eq!(got.mechanism(), Mechanism::Batch);
        assert_eq!(got.cause, None);
        // With `fail`, nothing that keeps data and nothing else at the level: refused.
        let strict = UrgencyPolicy {
            fallback: Fallback::Fail,
            ..policy
        };
        let err = resolve(Urgency::Bulk, &keeping, &strict).unwrap_err();
        assert_eq!(err.class(), ErrorClass::Unsupported);
        assert!(err.to_string().contains("MODEL_URGENCY_RETENTION"), "{err}");
        // A client that serves only a keeping mechanism serves nothing at all.
        let err =
            resolve(Urgency::Interactive, &Serves::only([background()]), &policy).unwrap_err();
        assert_eq!(err.class(), ErrorClass::Unsupported);
    }

    proptest! {
        /// `resolve` never returns a level lazier than asked, nor lazier than the ceiling, and
        /// what it returns is served.
        #[test]
        fn never_lazier_than_asked(
            asked in 0usize..3,
            ceiling in 0usize..3,
            fail in any::<bool>(),
            forbid in any::<bool>(),
            mechanisms in proptest::collection::vec(0usize..5, 0..6),
        ) {
            let all = [Mechanism::Stream, Mechanism::Background, Mechanism::Tier,
                       Mechanism::OffPeak, Mechanism::Batch];
            let serves = Serves::only(mechanisms.iter().map(|i| {
                let m = all[*i];
                MechanismSupport::new(m).retaining(
                    if matches!(m, Mechanism::Background | Mechanism::Batch) {
                        Retention::Temporary
                    } else {
                        Retention::None
                    })
            }));
            let policy = UrgencyPolicy {
                ceiling: Urgency::ALL[ceiling],
                fallback: if fail { Fallback::Fail } else { Fallback::Nearest },
                retention: if forbid { RetentionPolicy::Forbid } else { RetentionPolicy::Allow },
                job_max_wait: None,
                deferred_order: DeferredOrder::default(),
            };
            let asked = Urgency::ALL[asked];
            match resolve(asked, &serves, &policy) {
                Ok(got) => {
                    prop_assert!(got.served <= asked);
                    prop_assert!(got.served <= policy.ceiling);
                    prop_assert!(serves.all().contains(&got.support));
                    prop_assert!(!(forbid && got.support.retention.keeps()));
                    prop_assert_eq!(got.cause.is_some(), got.served < asked);
                }
                Err(e) => prop_assert_eq!(e.class(), ErrorClass::Unsupported),
            }
        }
    }

    #[test]
    fn the_words_are_the_levels_and_nothing_else() {
        for level in Urgency::ALL {
            assert_eq!(Urgency::parse(level.as_str()), Some(level));
            assert_eq!(Urgency::parse(&level.as_str().to_uppercase()), Some(level));
        }
        assert_eq!(Urgency::default(), Urgency::Interactive);
        for bad in ["", "now", "batch", "lazy", "1"] {
            assert_eq!(Urgency::parse(bad), None, "{bad:?}");
            assert_eq!(Fallback::parse(bad), None, "{bad:?}");
            assert_eq!(RetentionPolicy::parse(bad), None, "{bad:?}");
        }
        assert_eq!(Fallback::parse(" Fail "), Some(Fallback::Fail));
        assert_eq!(Fallback::parse("nearest"), Some(Fallback::Nearest));
        assert_eq!(
            RetentionPolicy::parse("FORBID"),
            Some(RetentionPolicy::Forbid)
        );
        assert_eq!(
            RetentionPolicy::parse("allow"),
            Some(RetentionPolicy::Allow)
        );
        assert!(Urgency::Interactive < Urgency::Deferred && Urgency::Deferred < Urgency::Bulk);
        assert_eq!(serde_json::to_string(&Urgency::Bulk).unwrap(), "\"bulk\"");
    }

    #[test]
    fn a_support_knows_its_wires() {
        let any = MechanismSupport::new(Mechanism::Batch);
        assert!(any.serves_wire(Wire::Responses) && any.serves_wire(Wire::Chat));
        let deepinfra = MechanismSupport::new(Mechanism::Batch).on_wires([Wire::Chat]);
        assert!(deepinfra.serves_wire(Wire::Chat));
        assert!(!deepinfra.serves_wire(Wire::Responses));
    }

    /// A writer the test reads back: what the subscriber rendered.
    #[derive(Clone, Default)]
    struct Captured(Arc<Cell<Vec<u8>>>);

    impl std::io::Write for Captured {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.with(|state| state.extend_from_slice(buf));
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    impl<'a> MakeWriter<'a> for Captured {
        type Writer = Self;
        fn make_writer(&'a self) -> Self::Writer {
            self.clone()
        }
    }

    fn logged(resolution: &Resolution) -> String {
        let sink = Captured::default();
        let subscriber = tracing_subscriber::fmt()
            .with_writer(sink.clone())
            .with_max_level(tracing::Level::WARN)
            .finish();
        tracing::subscriber::with_default(subscriber, || resolution.log());
        String::from_utf8(sink.0.get()).expect("utf-8")
    }

    #[test]
    fn a_dearer_call_writes_a_log_line_and_a_note_and_one_as_asked_writes_neither() {
        let dearer = resolve(Urgency::Bulk, &Serves::default(), &UrgencyPolicy::default()).unwrap();
        let line = logged(&dearer);
        for part in [
            "WARN",
            "asked=bulk",
            "served=interactive",
            "mechanism=stream",
            "cause=\"not_served\"",
        ] {
            assert!(line.contains(part), "{part} in {line}");
        }
        assert_eq!(
            dearer.note(),
            Some(UrgencyNote {
                asked: Urgency::Bulk,
                served: Urgency::Interactive,
                mechanism: Mechanism::Stream,
                cause: Downgrade::NotServed,
            })
        );
        let as_asked = resolve(
            Urgency::Interactive,
            &Serves::default(),
            &UrgencyPolicy::default(),
        )
        .unwrap();
        assert_eq!(logged(&as_asked), "");
        assert_eq!(as_asked.note(), None);
    }

    #[test]
    fn the_cap_on_a_jobs_wait_is_the_setting_else_the_window_else_none() {
        let hour = Duration::from_secs(3600);
        let day = Duration::from_secs(86_400);
        let default = UrgencyPolicy::default();
        assert_eq!(default.job_cap(Some(day)), Some(day));
        assert_eq!(default.job_cap(None), None);
        let capped = UrgencyPolicy {
            job_max_wait: Some(hour),
            ..default
        };
        assert_eq!(capped.job_cap(Some(day)), Some(hour));
        assert_eq!(capped.job_cap(None), Some(hour));
    }
}

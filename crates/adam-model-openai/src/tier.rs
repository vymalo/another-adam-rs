//! A cheaper service tier on the chat wire (ADR 0098, slice D7): `service_tier` in the body of a
//! [`Deferred`](adam_model::Urgency::Deferred) call, a retry budget for the answer "no capacity",
//! and the fallback to the ordinary request when the budget is spent.

use std::time::Duration;

use adam_model::{Mechanism, MechanismSupport};

/// A cheaper service tier a provider sells for work that can wait. Closed on purpose: a new
/// provider tier is a variant, and a host that names every one fails to compile until it says
/// what it does with it.
///
/// OpenAI's own flex is not here: its guide says it is "unavailable on GPT-6.2 Astra and GPT-6.2
/// Sol, and we won't be adding it to future models" (*verified 2026-11-29*,
/// <https://developers.openai.com/api/docs/guides/flex-processing>).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ServiceTier {
    /// DeepInfra: `service_tier: "flex"`, 20% below standard, best effort; the request "waits up to
    /// 10 minutes for available capacity", then runs or fails with a `429` that is not billed.
    /// A model that does not support it is served at the standard tier and price (*verified
    /// 2026-12-03*, <https://deepinfra.com/blog/flex-service-tier>).
    Flex,
    /// Fireworks: `service_tier: "spot"` (or the `-spot` model id), 50% of standard, best effort;
    /// "under high load, requests can return `429` or `503`, so retry or fall back to Standard".
    /// The page does not say whether `service_tier` goes in the body: it is sent there
    /// (*verified 2026-12-03* for the tier, *unverified* for the placement,
    /// <https://docs.fireworks.ai/guides/large-workloads>). Fireworks' flex is a model id, not a
    /// parameter, so it is not a [`ServiceTier`].
    Spot,
}

impl ServiceTier {
    /// The word sent as `service_tier`.
    #[must_use]
    pub const fn word(self) -> &'static str {
        match self {
            Self::Flex => "flex",
            Self::Spot => "spot",
        }
    }

    /// Read a word of a setting (`flex` or `spot`), in any letter case.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "flex" => Some(Self::Flex),
            "spot" => Some(Self::Spot),
            _ => None,
        }
    }

    /// What the client declares for the tier ([`Mechanism::Tier`]): the chat wire only, nothing
    /// kept at the provider, and DeepInfra's ten minutes as the window of flex.
    pub(crate) fn support(self) -> MechanismSupport {
        let support = MechanismSupport::new(Mechanism::Tier).on_wires([adam_model::Wire::Chat]);
        match self {
            Self::Flex => support.with_window(Duration::from_secs(10 * 60)),
            Self::Spot => support,
        }
    }
}

/// How hard a tier call tries before it is made again without the tier: the answers "no capacity"
/// it retries, how long it waits between them, and the most it waits in all. The wait honours a
/// `Retry-After` the provider sent, never beyond [`max_wait`](Self::max_wait).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TierBudget {
    /// Retries after the first attempt. `0`: no retry, the first "no capacity" falls back.
    pub retries: u32,
    /// The wait before the first retry; each later one doubles it.
    pub backoff: Duration,
    /// The most one wait, and the most all waits add up to.
    pub max_wait: Duration,
    /// What a spent budget does: `true` makes the call again without the tier, dearer, with the
    /// log line and the note; `false` ends it with the [`adam_model::ModelError::NoCapacity`] it got (class
    /// `Transient`, so the caller's own retry decides), for a deployment that refuses a dearer
    /// call than it asked for (`MODEL_URGENCY_FALLBACK=fail`).
    pub fall_back: bool,
}

impl Default for TierBudget {
    /// Two retries, after 2 s and 4 s, never more than 30 s of waiting: a flex request has
    /// already waited up to ten minutes at the provider, and spot answers at once, so a short
    /// budget is enough to ride out a blip and the call then costs the standard price rather than
    /// holding a run.
    fn default() -> Self {
        Self {
            retries: 2,
            backoff: Duration::from_secs(2),
            max_wait: Duration::from_secs(30),
            fall_back: true,
        }
    }
}

impl TierBudget {
    /// The wait before retry number `retry` (counted from 0), or `None` when the budget is spent:
    /// `retries` used, or `spent` plus the wait over [`max_wait`](Self::max_wait).
    pub(crate) fn wait(
        &self,
        retry: u32,
        asked: Option<Duration>,
        spent: Duration,
    ) -> Option<Duration> {
        if retry >= self.retries {
            return None;
        }
        let own = self
            .backoff
            .saturating_mul(2u32.saturating_pow(retry))
            .min(self.max_wait);
        let wait = asked.map_or(own, |a| a.min(self.max_wait));
        (spent.saturating_add(wait) <= self.max_wait).then_some(wait)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_and_the_support() {
        assert_eq!(ServiceTier::Flex.word(), "flex");
        assert_eq!(ServiceTier::parse(" SPOT "), Some(ServiceTier::Spot));
        assert_eq!(ServiceTier::parse("batch"), None);
        let flex = ServiceTier::Flex.support();
        assert_eq!(flex.window, Some(Duration::from_secs(600)));
        assert!(flex.serves_wire(adam_model::Wire::Chat));
        assert!(!flex.serves_wire(adam_model::Wire::Responses));
        assert!(!flex.retention.keeps());
        assert_eq!(ServiceTier::Spot.support().window, None);
    }

    #[test]
    fn the_budget_doubles_is_capped_and_ends() {
        let b = TierBudget::default();
        let s = Duration::ZERO;
        assert_eq!(b.wait(0, None, s), Some(Duration::from_secs(2)));
        assert_eq!(
            b.wait(1, None, Duration::from_secs(2)),
            Some(Duration::from_secs(4))
        );
        assert_eq!(
            b.wait(2, None, Duration::from_secs(6)),
            None,
            "retries used"
        );
        // A Retry-After is honoured up to the cap, and the total stays inside it.
        assert_eq!(
            b.wait(0, Some(Duration::from_secs(5)), s),
            Some(Duration::from_secs(5))
        );
        assert_eq!(
            b.wait(0, Some(Duration::from_secs(600)), s),
            Some(Duration::from_secs(30))
        );
        assert_eq!(
            b.wait(1, Some(Duration::from_secs(20)), Duration::from_secs(20)),
            None
        );
        let none = TierBudget { retries: 0, ..b };
        assert_eq!(none.wait(0, None, s), None);
    }
}

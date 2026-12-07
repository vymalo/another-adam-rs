//! What a deployment says about a run that goes on at another model, gateway or wire (ADR 0097,
//! decision 5, amended 2026-11-29).

use serde::{Deserialize, Serialize};

/// Whether a run asks its person before its first call on another binding (`MODEL_SWITCH_CONFIRM`):
/// a model, a gateway or a wire that differs from the one of the run's last call.
///
/// The warning is the same either way: the person is told what the switch costs (the cache of the
/// conversation is lost; on another wire the whole conversation is rendered anew; what the provider
/// kept for its own model, encrypted reasoning and signatures, is dropped). This only decides
/// whether the run **waits** for a yes. A switch nobody chose (the locked-model fallback), and a
/// run nobody can answer (a schedule's firing), never wait.
///
/// Closed on purpose: a new value must fail to compile in every host that matches on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SwitchConfirm {
    /// The run parks on a question and calls the new binding only after a yes; any other answer
    /// keeps the run on its old binding. The default (the owner's answer, 2026-11-29).
    #[default]
    On,
    /// The run says what the switch costs and goes on.
    Off,
}

impl SwitchConfirm {
    /// The word a setting spells it with: `on` or `off`.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::On => "on",
            Self::Off => "off",
        }
    }

    /// Read the word of `MODEL_SWITCH_CONFIRM`: `on` or `off`, in any letter case. `None` for
    /// anything else, which a deployment refuses at startup.
    #[must_use]
    pub fn parse(word: &str) -> Option<Self> {
        match word.trim().to_ascii_lowercase().as_str() {
            "on" => Some(Self::On),
            "off" => Some(Self::Off),
            _ => None,
        }
    }
}

impl std::fmt::Display for SwitchConfirm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_words_are_on_and_off_and_nothing_else() {
        assert_eq!(SwitchConfirm::parse("on"), Some(SwitchConfirm::On));
        assert_eq!(SwitchConfirm::parse(" OFF "), Some(SwitchConfirm::Off));
        for bad in ["", "warn", "yes", "true", "1"] {
            assert_eq!(SwitchConfirm::parse(bad), None, "{bad:?}");
        }
        assert_eq!(SwitchConfirm::default(), SwitchConfirm::On);
        assert_eq!(SwitchConfirm::Off.to_string(), "off");
    }
}

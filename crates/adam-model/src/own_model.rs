//! The chat name of a person's own model (`own.<provider>.<slug>`).
//!
//! The model gateway mints these names and decides whether a name is the caller's. The engine only
//! tells a well-formed one from any other string, so a pick that names one passes through to the
//! gateway unchanged. Nothing here parses a name back into a provider's model id.

/// What every own model name starts with.
pub const OWN_MODEL_PREFIX: &str = "own.";

/// The longest chat name, in bytes.
pub const MAX_OWN_MODEL_NAME: usize = 64;

/// Whether `alias` is the shape of a person's own model: [`OWN_MODEL_PREFIX`], at least one more
/// character, only `a-z`, `0-9`, `.`, `_` and `-`, and at most [`MAX_OWN_MODEL_NAME`] bytes.
///
/// It says nothing about whether the name exists or belongs to anyone.
#[must_use]
pub fn is_own_model_alias(alias: &str) -> bool {
    alias.len() <= MAX_OWN_MODEL_NAME
        && alias
            .strip_prefix(OWN_MODEL_PREFIX)
            .is_some_and(|rest| !rest.is_empty())
        && alias
            .bytes()
            .all(|b| matches!(b, b'a'..=b'z' | b'0'..=b'9' | b'.' | b'_' | b'-'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_shape_of_an_own_name() {
        for ok in ["own.openai.gpt-4.1", "own.x", "own.a_b-1.2"] {
            assert!(is_own_model_alias(ok), "{ok}");
        }
        let longest = format!("own.{}", "a".repeat(60));
        assert!(is_own_model_alias(&longest));
        for bad in [
            "",
            "own",
            "own.",
            "Own.x",
            "own.A",
            "own.deepinfra.Qwen_Q-1.5",
            "own.a b",
            "own.a/b",
            "own.a:b",
            "own.\u{e9}",
            "gpt-4.1",
            &format!("own.{}", "a".repeat(61)),
        ] {
            assert!(!is_own_model_alias(bad), "{bad}");
        }
    }
}

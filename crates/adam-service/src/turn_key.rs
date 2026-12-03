//! `TURN_SIGNING_*`: the process's turn key, built only with the `signing` feature (ADR 0068).

/// `TURN_SIGNING_KEY_FILE`, `TURN_SIGNING_KEY_ID`, `TURN_VERIFY_KEYS_FILE`: the turn keys, `None`
/// when the key file is unset. A key file that cannot be read or is not an Ed25519 private key, a
/// bad id, a bad verify set, or an id or a set without a key file, is a problem naming the
/// variable, never a key.
pub(crate) fn parse_turn_keys(
    get: &impl Fn(&str) -> Option<String>,
    problems: &mut Vec<String>,
) -> Option<adam_core::turn::DynTurnKeys> {
    use adam_core::turn::{Ed25519TurnKeys, KeyId};
    let kid = get("TURN_SIGNING_KEY_ID");
    let verify = get("TURN_VERIFY_KEYS_FILE");
    let Some(key) = get("TURN_SIGNING_KEY_FILE") else {
        for (name, value) in [
            ("TURN_SIGNING_KEY_ID", &kid),
            ("TURN_VERIFY_KEYS_FILE", &verify),
        ] {
            if value.is_some() {
                problems.push(format!("{name} needs TURN_SIGNING_KEY_FILE"));
            }
        }
        return None;
    };
    let kid = match kid.map(|kid| KeyId::new(kid.trim())) {
        None => None,
        Some(Ok(kid)) => Some(kid),
        Some(Err(e)) => {
            problems.push(format!("TURN_SIGNING_KEY_ID: {e}"));
            return None;
        }
    };
    let verify = verify.map(|path| std::path::PathBuf::from(path.trim()));
    match Ed25519TurnKeys::from_files(std::path::Path::new(key.trim()), kid, verify.as_deref()) {
        Ok(keys) => Some(std::sync::Arc::new(keys)),
        Err(e) => {
            problems.push(format!("TURN_SIGNING_KEY_FILE: {e}"));
            None
        }
    }
}

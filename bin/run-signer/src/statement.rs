//! The person and the prompt nonce a run's `Prompt-Statement` names.
//!
//! The sidecar reads two things from the statement:
//!
//! * `sub`, the person the prompt is for, a member of a JWS statement's payload. The run's leaf
//!   names the person and the run (see the crate's README), so the sidecar has to read it: it binds
//!   the run's key to the person, and a run whose person changes is refused rather than re-keyed.
//! * the prompt's 8-byte nonce, from a COSE statement's protected header. It is what the request
//!   signature binds, so a signature cannot be moved to another prompt.
//!
//! **A known gap** (adam ADR 0068, *Amended 2026-12-01*): a COSE statement does not carry the person
//! (its verifier knows the person), and a JWS statement carries no 8-byte nonce. So today the
//! sidecar names the person from a JWS statement and signs with the prompt's nonce `null`, which a
//! verifier of the COSE profile refuses with the JWS statement itself; a COSE statement is refused
//! here for naming no person. Where the sidecar takes the person from under the COSE profile is an
//! open question.
//!
//! The value itself is read by `adam_model::PromptStatement`, the same type the agent carries: the
//! form (a compact JWS or a `COSE_Sign1`, at most [`MAX_PROMPT_SIGNATURE_BYTES`]) is checked there,
//! so the sidecar declines exactly what the agent declines, and [`person`] and [`prompt_nonce`]
//! read the two values.
//!
//! Nothing is verified here: a signature is the gateway's to check, against the CA the sidecar
//! trusts. What is read here is only what the sidecar's own key needs. In particular `sub` is
//! **not** verified: the gateway is the only verifier, and see the README on what that means.
//!
//! [`MAX_PROMPT_SIGNATURE_BYTES`]: adam_model::MAX_PROMPT_SIGNATURE_BYTES
//! [`person`]: adam_model::PromptStatement::person
//! [`prompt_nonce`]: adam_model::PromptStatement::prompt_nonce

use adam_core::turn::RunSubject;
use adam_error::{Classify, ErrorClass};
use adam_model::PromptStatement;

/// The two values the sidecar reads from a prompt statement.
#[derive(Clone, PartialEq, Eq)]
pub struct PromptIdentity {
    /// The `sub` of the statement's payload: the person the run's leaf names.
    pub person: String,
    /// The statement's 8-byte nonce, which the request signature binds; `None` for a JWS
    /// statement, which has none (see the module's known gap).
    pub nonce: Option<[u8; 8]>,
}

impl std::fmt::Debug for PromptIdentity {
    /// Says that both are there, never their values: a statement is a person's signed prompt.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PromptIdentity")
            .field("person", &"[set]")
            .field("nonce", &self.nonce.map(|_| "[set]"))
            .finish()
    }
}

/// The person and the prompt nonce of `statement` (the `Prompt-Statement` header value).
///
/// # Errors
///
/// [`StatementError`]: it is not a prompt signature of at most
/// [`MAX_PROMPT_SIGNATURE_BYTES`](adam_model::MAX_PROMPT_SIGNATURE_BYTES) (a compact JWS or a
/// `COSE_Sign1`), it names no person (a COSE statement, or a JWS payload with no `sub`), or the
/// person is longer than [`RunSubject::MAX_PERSON_LEN`]. No error repeats a value.
pub fn person_and_nonce(statement: &str) -> Result<PromptIdentity, StatementError> {
    let parsed =
        PromptStatement::new(statement, None).map_err(|_| StatementError::NotAStatement)?;
    let person = parsed.person().map_err(|_| StatementError::NoPerson)?;
    if person.len() > RunSubject::MAX_PERSON_LEN {
        return Err(StatementError::PersonTooLong);
    }
    let nonce = parsed.prompt_nonce().ok();
    Ok(PromptIdentity { person, nonce })
}

/// Why a `Prompt-Statement` does not name a person and a prompt. Carries no value. Classified as
/// [`ErrorClass::Invalid`]: the same statement never works.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum StatementError {
    /// Not a prompt signature: neither a compact JWS (three base64url segments) nor a
    /// `COSE_Sign1`, or longer than 8 KiB. A JWS payload that is not a JSON object is
    /// [`NoPerson`](Self::NoPerson), because that is what `adam-model` reports for it.
    #[error("the prompt statement is not a compact JWS or a COSE_Sign1 of at most 8 KiB")]
    NotAStatement,
    /// The statement names no person: a COSE statement, or a JWS payload with no `sub`, an empty
    /// one or one that is not a string.
    #[error("the prompt statement names no person")]
    NoPerson,
    /// The `sub` is longer than [`RunSubject::MAX_PERSON_LEN`] bytes.
    #[error(
        "the prompt statement's person is longer than {max} bytes",
        max = RunSubject::MAX_PERSON_LEN
    )]
    PersonTooLong,
}

impl StatementError {
    /// The refusal's detail, for the problem document and the log line: no value of the statement.
    pub const fn detail(self) -> &'static str {
        match self {
            Self::NotAStatement => {
                "the Prompt-Statement is not a compact JWS or a COSE_Sign1 of at most 8 KiB"
            }
            Self::NoPerson => "the prompt statement names no person (sub)",
            Self::PersonTooLong => "the prompt statement's person is too long",
        }
    }
}

impl Classify for StatementError {
    fn class(&self) -> ErrorClass {
        ErrorClass::Invalid
    }
}

#[cfg(test)]
mod tests {
    use adam_model::MAX_PROMPT_SIGNATURE_BYTES;
    use base64::Engine as _;
    use serde_json::{Value, json};

    use super::*;

    fn statement(payload: Value) -> String {
        let header = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(br#"{"alg":"EdDSA","typ":"prompt-statement/v1"}"#);
        let payload = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(serde_json::to_vec(&payload).unwrap());
        let signature = base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(b"a signature");
        format!("{header}.{payload}.{signature}")
    }

    #[test]
    fn a_jws_statement_names_the_person_and_no_nonce() {
        let identity =
            person_and_nonce(&statement(json!({"jti": "jti-1", "sub": "person-1"}))).unwrap();
        assert_eq!(identity.person, "person-1");
        assert_eq!(identity.nonce, None);
        assert!(!format!("{identity:?}").contains("person-1"));
    }

    /// The known gap: a COSE statement carries the nonce and not the person.
    #[test]
    fn a_cose_statement_names_no_person() {
        let cose = adam_core::turn::testkit::prompt_signature([1; 8], Some(b"facts"));
        assert_eq!(person_and_nonce(&cose), Err(StatementError::NoPerson));
    }

    #[test]
    fn a_missing_sub_names_no_person() {
        for payload in [
            json!({"jti": "jti-1"}),
            json!({"jti": "jti-1", "sub": ""}),
            json!({"jti": "jti-1", "sub": 7}),
            json!({"jti": "jti-1", "sub": null}),
        ] {
            assert_eq!(
                person_and_nonce(&statement(payload.clone())),
                Err(StatementError::NoPerson),
                "{payload}"
            );
        }
    }

    #[test]
    fn a_non_jws_is_refused() {
        let good = statement(json!({"jti": "jti-1", "sub": "person-1"}));
        let payload = good.split('.').nth(1).unwrap();
        for bad in [
            String::new(),
            "not-a-jws".to_owned(),
            format!("{good}.extra"),
            format!(".{payload}.sig"),
            format!("header.{payload}."),
            format!("header.{payload}"),
            "header.%%%.signature".to_owned(),
        ] {
            assert_eq!(
                person_and_nonce(&bad),
                Err(StatementError::NotAStatement),
                "{bad:?}"
            );
        }
        // A payload that is a compact JWS's but not a JSON object names no person: the form is
        // `adam-model`'s now, and it does not read the payload.
        for payload in ["bm90IGpzb24", "WzEsMl0"] {
            let bad = format!("header.{payload}.signature");
            assert_eq!(
                person_and_nonce(&bad),
                Err(StatementError::NoPerson),
                "{bad:?}"
            );
        }
    }

    /// The bound `adam-model` sets, which the README states: a longer statement is refused here too.
    #[test]
    fn an_oversized_statement_is_refused() {
        let oversized = format!("{}.b.c", "a".repeat(MAX_PROMPT_SIGNATURE_BYTES));
        assert_eq!(
            person_and_nonce(&oversized),
            Err(StatementError::NotAStatement)
        );
        // An empty header segment, which `adam-model` refuses: not a compact JWS.
        assert_eq!(
            person_and_nonce("..sig"),
            Err(StatementError::NotAStatement)
        );
        // An empty payload is a detached payload (RFC 7515 Appendix F), which `adam-model` admits
        // and which names no person here.
        assert_eq!(person_and_nonce("e30..c2ln"), Err(StatementError::NoPerson));
    }

    #[test]
    fn an_oversized_person_is_refused() {
        let person = "p".repeat(RunSubject::MAX_PERSON_LEN + 1);
        assert_eq!(
            person_and_nonce(&statement(json!({"jti": "jti-1", "sub": person}))),
            Err(StatementError::PersonTooLong)
        );
        let person = "p".repeat(RunSubject::MAX_PERSON_LEN);
        assert_eq!(
            person_and_nonce(&statement(json!({"jti": "jti-1", "sub": person})))
                .unwrap()
                .person
                .len(),
            RunSubject::MAX_PERSON_LEN
        );
    }

    #[test]
    fn each_error_has_a_class_and_a_detail() {
        for error in [
            StatementError::NotAStatement,
            StatementError::NoPerson,
            StatementError::PersonTooLong,
        ] {
            assert_eq!(error.class(), ErrorClass::Invalid);
            assert!(!error.detail().is_empty());
            assert!(!format!("{error:?}").contains("person-1"));
        }
    }
}

//! A `rediss://` URL in `VERIFY_REDIS_URL` must not panic for want of a rustls crypto provider (0.18.0 did, in production, on the
//! first connect: "Could not automatically determine the process-level CryptoProvider"). This file is its own process, so no other
//! test has installed a provider: the connect fails the ordinary way, as an error.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use adam_service::{IdentityConfig, VerifyConfig, VerifyError};
use secrecy::SecretString;

#[tokio::test]
async fn a_rediss_url_with_no_provider_installed_is_an_error_and_not_a_panic() {
    assert!(
        rustls::crypto::CryptoProvider::get_default().is_none(),
        "this test needs a process with no default provider"
    );
    let config = VerifyConfig {
        // Nothing listens on port 1: the connect is refused, after the TLS configuration was built.
        redis_url: SecretString::from("rediss://:pw@127.0.0.1:1".to_owned()),
        cluster: false,
        ca_file: None,
        records_prefix: "edge:".to_owned(),
        replay_prefix: None,
        idp_keys: vec![vec![7; 32]],
    };
    let result = config.policy(&IdentityConfig::default(), "chat").await;
    assert!(matches!(result, Err(VerifyError::Redis)), "{result:?}");
    assert!(rustls::crypto::CryptoProvider::get_default().is_some());
}

//! Error classification.

use super::*;
use adam_error::Classify;

fn class_of(kind: impl Into<ErrorKind>) -> ErrorClass {
    classify(mongodb::error::Error::from(kind.into())).class()
}

#[test]
fn driver_errors_are_classified_by_what_they_mean() {
    let io = std::io::Error::from(std::io::ErrorKind::ConnectionRefused);
    assert_eq!(class_of(io), ErrorClass::Transient);
    let decode = bson::from_document::<u32>(doc! {}).unwrap_err();
    assert_eq!(class_of(decode), ErrorClass::Corrupt);
    assert_eq!(
        class_of(ErrorKind::SessionsNotSupported),
        ErrorClass::Internal
    );
    assert_eq!(
        classify(mongodb::error::Error::custom("x")).class(),
        ErrorClass::Internal
    );
}

#[test]
fn the_driver_error_is_kept_as_the_source() {
    let e = classify(std::io::Error::from(std::io::ErrorKind::TimedOut).into());
    assert!(e.is_retryable());
    assert!(std::error::Error::source(&e).is_some_and(|s| s.is::<mongodb::error::Error>()));
}

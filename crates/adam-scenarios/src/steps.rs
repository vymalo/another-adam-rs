//! Step definitions. Steps use real crates; a step that asserts only what it just set is a tautology
//! and does not belong here.
//!
//! They are registered by hand, with a regex and a function, not with `#[given]`: those attributes
//! expand to `std::sync::LazyLock`, which ADR 0101 bans. Name a capture group `(?<name>..)` and read
//! it with `capture`.

use adam_error::ErrorClass;
use cucumber::step::{Collection, Context};
use futures::future::LocalBoxFuture;
use regex::Regex;

use crate::world::ScenarioWorld;

fn class_named(name: &str) -> ErrorClass {
    match name {
        "Transient" => ErrorClass::Transient,
        "RateLimited" => ErrorClass::RateLimited,
        "Conflict" => ErrorClass::Conflict,
        "Invalid" => ErrorClass::Invalid,
        "NotFound" => ErrorClass::NotFound,
        "Rejected" => ErrorClass::Rejected,
        "Unauthenticated" => ErrorClass::Unauthenticated,
        "Unsupported" => ErrorClass::Unsupported,
        "Corrupt" => ErrorClass::Corrupt,
        "Internal" => ErrorClass::Internal,
        other => panic!("no error class named {other:?}"),
    }
}

fn yes_no(word: &str) -> bool {
    match word {
        "yes" => true,
        "no" => false,
        other => panic!("expected \"yes\" or \"no\", got {other:?}"),
    }
}

fn capture<'a>(ctx: &'a Context, name: &str) -> &'a str {
    ctx.matches
        .iter()
        .find(|(n, _)| n.as_deref() == Some(name))
        .map(|(_, v)| v.as_str())
        .unwrap_or_else(|| panic!("the step has no capture named {name:?}"))
}

fn class(world: &ScenarioWorld) -> ErrorClass {
    world
        .class
        .unwrap_or_else(|| panic!("a Given step sets the class first"))
}

fn an_error_of_class<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move { world.class = Some(class_named(capture(&ctx, "class"))) })
}

fn retrying_is<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(
        async move { assert_eq!(class(world).is_retryable(), yes_no(capture(&ctx, "answer"))) },
    )
}

fn alerting_is<'a>(world: &'a mut ScenarioWorld, ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(
        async move { assert_eq!(class(world).should_alert(), yes_no(capture(&ctx, "answer"))) },
    )
}

fn is_permanent<'a>(world: &'a mut ScenarioWorld, _ctx: Context) -> LocalBoxFuture<'a, ()> {
    Box::pin(async move { assert!(class(world).is_permanent()) })
}

/// Every step of every feature.
pub fn collection() -> Collection<ScenarioWorld> {
    let re = |pattern: &str| {
        Regex::new(pattern).unwrap_or_else(|e| panic!("bad step pattern {pattern}: {e}"))
    };
    let collection = Collection::new()
        .given(
            None,
            re(r#"^an error of class "(?<class>[A-Za-z]+)"$"#),
            an_error_of_class,
        )
        .then(
            None,
            re(r#"^retrying is "(?<answer>[a-z]+)"$"#),
            retrying_is,
        )
        .then(
            None,
            re(r#"^alerting an operator is "(?<answer>[a-z]+)"$"#),
            alerting_is,
        )
        .then(None, re(r"^the error is permanent$"), is_permanent);
    crate::uploads::register(collection)
}

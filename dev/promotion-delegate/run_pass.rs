//! Runs ONE promotion pass against a delegate over A2A and prints what happened (ADR 0096, slice P4),
//! for `cargo xtask dev e2e promotion`.
//!
//! The binaries cannot host an `a2a` pass yet (no durable evidence store, ADR 0096 slice P2 note), so
//! this builds the pass from the same parts `adam-agent` and `adam-coder` will use: the in-process L1,
//! evidence and lesson stores of `adam-memory-testkit`, the local rule (`PassLocal`) and `A2aPass`.
//! It makes two candidates (one with a safe remedy, one with a risky one), runs the pass with no
//! watermark, and prints one `key=value` line per fact, then the lessons L2 serves:
//!
//! ```text
//! candidates=2
//! promoted=1
//! rejected=1
//! deferred=0
//! watermark_advanced=true
//! lesson root_cause=... remedy=... review=delegate:... rationale=...
//! ```
//!
//! ```sh
//! DELEGATE_URL=http://127.0.0.1:8095 DELEGATE_TOKEN=dev-token \
//!   cargo run -p adam-memory-a2a --example promotion-pass --locked
//! ```

use std::time::Duration;

use adam_memory::{
    EvidenceDraft, LessonSettings, Outcome, PassInput, PassLocal, PromotionPass, Scrubber,
};
use adam_memory_a2a::{A2aPass, Delegate};
use adam_memory_testkit::PassFixture;
use secrecy::SecretString;

const SAFE: &str = "the lockfile is out of date";
const RISKY: &str = "the cache holds a stale build";

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let url = std::env::var("DELEGATE_URL").unwrap_or_else(|_| "http://127.0.0.1:8095".to_owned());
    let token = std::env::var("DELEGATE_TOKEN").unwrap_or_else(|_| "dev-token".to_owned());

    let fixture = PassFixture::standalone();
    // One candidate the sample approves: this process's L1 saw it succeed and another L1 scope sent
    // evidence ("regenerate the lockfile").
    fixture.make_candidate(SAFE).await;
    // One it rejects: two other scopes agree on a remedy that teaches a risky command.
    let now = adam_core::Timestamp::now();
    for label in ["l1:scope-a", "l1:scope-b"] {
        let draft = EvidenceDraft::new(
            fixture.audience.clone(),
            label,
            RISKY,
            now - adam_core::time::span_of(Duration::from_secs(3_600)),
            now - adam_core::time::span_of(Duration::from_secs(60)),
        )
        .remedy("rm -rf the cache directory and rebuild")
        .counts(3, 0, 3, 3)
        .last_outcomes([Outcome::Success; 3]);
        fixture.evidence.submit(draft).await?;
    }

    let delegate = Delegate::new(&url, SecretString::from(token))?.timeout(Duration::from_secs(30));
    let local = PassLocal::new(
        fixture.l1.clone(),
        fixture.l1_scope.clone(),
        fixture.l1_label.clone(),
        fixture.evidence.clone(),
        fixture.memory.clone(),
    );
    let settings = LessonSettings::new(Scrubber::new(|text| text.to_owned()));
    let pass = A2aPass::new(local, fixture.memory.clone(), settings, delegate)
        .scope_label(fixture.memory_scope.as_str());

    let input: PassInput = fixture.input();
    let report = pass.run(&input).await?;

    println!(
        "candidates={}",
        report.promoted.len() + report.rejected.len() + report.deferred.len()
    );
    println!("promoted={}", report.promoted.len());
    println!("rejected={}", report.rejected.len());
    for (_, reason) in &report.rejected {
        println!("rejected_reason={reason}");
    }
    println!("deferred={}", report.deferred.len());
    println!(
        "watermark_advanced={}",
        report.next_watermark >= input.now && Some(report.next_watermark) != input.watermark
    );
    for lesson in fixture.memory.recall(&fixture.audience).await? {
        println!(
            "lesson root_cause={} | remedy={} | review={} | rationale={}",
            lesson.root_cause, lesson.remedy, lesson.provenance.review, lesson.rationale
        );
    }
    Ok(())
}

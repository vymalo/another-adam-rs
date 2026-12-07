//! The reviewer conformance cases against the test reviewers: `ApproveAll` and `RejectAll` are
//! reachable reviewers and `UnreachableReviewer` is the one that cannot answer. There is no agent
//! behind any of them (that adapter is 0081's M8).

use std::sync::Arc;

use adam_memory::DynReviewer;
use adam_memory_testkit::{ApproveAll, RejectAll, UnreachableReviewer};

fn approve() -> DynReviewer {
    Arc::new(ApproveAll::default())
}

fn unreachable() -> DynReviewer {
    Arc::new(UnreachableReviewer)
}

adam_memory_testkit::reviewer_conformance!(crate::approve, crate::unreachable);

mod reject_all {
    use super::*;

    fn reject() -> DynReviewer {
        Arc::new(RejectAll::default())
    }

    adam_memory_testkit::reviewer_conformance!(crate::reject_all::reject);
}

//! The in-memory job provider of `adam-model` passes the job port's conformance suite, with and
//! without a lookup by key.
#![allow(clippy::unwrap_used, clippy::expect_used)] // tests assert by unwrapping

use std::sync::Arc;

use adam_model::{DynModel, JobId, MockJobs, MockModel};
use adam_model_testkit::JobsFixture;

struct Memory {
    jobs: Arc<MockJobs>,
}

fn plain() -> Memory {
    Memory {
        jobs: Arc::new(MockJobs::new()),
    }
}

#[async_trait::async_trait]
impl JobsFixture for Memory {
    async fn client(&self) -> DynModel {
        Arc::new(MockModel::new().with_jobs(Arc::clone(&self.jobs)))
    }

    async fn finish(&self, id: &JobId, text: &str) {
        self.jobs.finish_text(id, text);
    }
}

mod without_lookup {
    use super::*;
    adam_model_testkit::model_jobs_conformance!(plain);
}

mod with_lookup {
    use super::*;

    fn finding() -> Memory {
        Memory {
            jobs: Arc::new(MockJobs::new().found_by_key().idempotent_submit()),
        }
    }

    adam_model_testkit::model_jobs_conformance!(finding);
}

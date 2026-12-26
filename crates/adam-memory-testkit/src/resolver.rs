//! The conformance suite of a [`ScopeResolver`](adam_memory::ScopeResolver) that keeps people apart.

/// The cases. Each takes a function that makes the resolver of one agent.
pub mod person_scope_cases {
    use adam_error::{Classify, ErrorClass};
    use adam_memory::{Access, DynScopeResolver, Reader, RunScope, RunSubject};

    /// Makes the resolver of the agent it is given.
    pub type Make = fn(&str) -> DynScopeResolver;

    /// The one server that calls for everybody.
    const SERVER: &str = "server";

    fn run(person: &str) -> RunSubject {
        RunSubject::new(SERVER).person(Reader::new(person))
    }

    async fn scope(make: Make, agent: &str, subject: &RunSubject) -> RunScope {
        make(agent).resolve(subject).await.expect("a scope")
    }

    fn apart(a: &RunScope, b: &RunScope) {
        assert_ne!(a.l1, b.l1, "one L1 scope for two memories");
        assert_ne!(a.l2, b.l2, "one L2 scope for two memories");
    }

    /// Two people behind one calling server have two memories, in both tiers.
    pub async fn two_people_behind_one_caller_are_apart(make: Make) {
        apart(
            &scope(make, "writer", &run("ada")).await,
            &scope(make, "writer", &run("ben")).await,
        );
    }

    /// The person's memory does not depend on the server that calls.
    pub async fn the_caller_changes_nothing(make: Make) {
        let elsewhere = RunSubject::new("another-server").person(Reader::new("ada"));
        assert_eq!(
            scope(make, "writer", &run("ada")).await,
            scope(make, "writer", &elsewhere).await
        );
    }

    /// Two agents of one person have two memories.
    pub async fn two_agents_are_apart(make: Make) {
        apart(
            &scope(make, "writer", &run("ada")).await,
            &scope(make, "coder", &run("ada")).await,
        );
    }

    /// A project's members share its memory, and it is nobody's own nor another project's.
    pub async fn a_project_is_shared_and_apart(make: Make) {
        let ada = scope(
            make,
            "writer",
            &run("ada").project("p-1", Some(Access::Write)),
        )
        .await;
        assert_eq!(
            ada,
            scope(
                make,
                "writer",
                &run("ben").project("p-1", Some(Access::Write))
            )
            .await
        );
        apart(&ada, &scope(make, "writer", &run("ada")).await);
        apart(&ada, &scope(make, "writer", &run("p-1")).await);
        apart(
            &ada,
            &scope(
                make,
                "writer",
                &run("ada").project("p-2", Some(Access::Write)),
            )
            .await,
        );
    }

    /// A run in a project never falls back to the person's own memory: with no memory of the
    /// project it has none, and one that may only read says so.
    pub async fn a_project_run_never_uses_the_persons_own(make: Make) {
        let error = make("writer")
            .resolve(&run("ada").project("p-1", None))
            .await
            .expect_err("no memory in this chat");
        assert_eq!(error.class(), ErrorClass::Rejected, "{error}");
        let may = |access| run("ada").project("p-1", Some(access));
        let write = scope(make, "writer", &may(Access::Write)).await;
        let read = scope(make, "writer", &may(Access::Read)).await;
        assert_eq!((write.access, read.access), (Access::Write, Access::Read));
        assert_eq!((&write.l1, &write.l2), (&read.l1, &read.l2));
        assert_eq!(write.shared_as.as_deref(), Some("writer"));
    }

    /// Agents of one project share its lessons, and each says which of them learned.
    pub async fn a_projects_agents_share_its_lessons(make: Make) {
        let subject = run("ada").project("p-1", Some(Access::Write));
        let writer = scope(make, "writer", &subject).await;
        let coder = scope(make, "coder", &subject).await;
        assert_eq!(writer.l2, coder.l2);
        assert_ne!(writer.shared_as, coder.shared_as);
    }

    /// A run with no verified person has no memory, in a project too.
    pub async fn nobody_has_no_memory(make: Make) {
        for subject in [
            RunSubject::new(SERVER),
            RunSubject::new(SERVER).project("p-1", Some(Access::Write)),
            run(" "),
        ] {
            let error = make("writer")
                .resolve(&subject)
                .await
                .expect_err("no person, no memory");
            assert_eq!(error.class(), ErrorClass::Rejected, "{error}");
        }
    }
}

/// Write the cases of [`person_scope_cases`] for `$make`, a `fn(&str) -> DynScopeResolver` that
/// takes the agent's name.
#[macro_export]
macro_rules! person_scope_conformance {
    ($make:path) => {
        $crate::person_scope_conformance!(@cases $make,
            two_people_behind_one_caller_are_apart,
            the_caller_changes_nothing,
            two_agents_are_apart,
            a_project_is_shared_and_apart,
            a_project_run_never_uses_the_persons_own,
            a_projects_agents_share_its_lessons,
            nobody_has_no_memory,
        );
    };
    (@cases $make:path, $($case:ident,)+) => {
        #[allow(missing_docs)]
        mod person_scope_conformance {
            $(
                #[::tokio::test(flavor = "multi_thread")]
                async fn $case() {
                    $crate::person_scope_cases::$case($make).await;
                }
            )+
        }
    };
}

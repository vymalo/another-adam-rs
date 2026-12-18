# Person access: refusals and limits

**Every doubt is a refusal, and nothing falls back to the App.** Refused:

- a run with no verified person;
- an assertion that is gone or was read by another process;
- a lease the orchestrator refuses (`lease_refused`, `job_over`, `not_linked`, `needs_relink`, `503`);
- GitHub unreachable or rejecting the token;
- a repository the person cannot see.

A lease or GitHub that cannot be reached is `transient` (the step is tried again). The rest are permanent tool errors the
model reports to the person.

Limits:

- The check works where the message is read and the tools run in one process (`ROLE=all`). In a split deployment the worker holds no assertion and refuses every check. Leave the lease key unset there until the assertion can travel (open question in the pull request).
- `open_pull_request` and `create_repository` are not checked: the first follows a push that was, the second is the
  person's own consent form.
- Without a lease key nothing is asked.

Tests: `crates/adam-coder/tests/person_access.rs`, `crates/adam-person/tests/access.rs`.

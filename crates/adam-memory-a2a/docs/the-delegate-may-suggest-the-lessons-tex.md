# The delegate may suggest the lesson's text

All of these are `PassError::Adapter { class, .. }` (or `Memory`), and a failed pass answers `Err`, so the caller keeps
its watermark. A candidate the answer omits is `Deferral::NoVerdict`; a delegate's `defer` is `Deferral::Delegate`;
candidates past 64 or 256 KiB of request are left to the next pass (`NoVerdict`).

## The delegate may suggest the lesson's text

An `approve` may carry `remedy` and `rationale`, and echo `root_cause` and `audience`. The suggestion is checked before
any write with the `LessonSettings` the deployment's `Memory` was built with (`adam_memory::prepare`: the scrubber, the
redaction marker, the address check and the size bounds), and it must keep the candidate's root cause and audience. A
suggestion that fails is **that verdict's** rejection with the reason `suggestion_refused`; the other verdicts stand and
the candidate is judged again next pass. The lesson's `provenance.review` is `delegate`, or `delegate:<pass id>` when
the text is the delegate's.

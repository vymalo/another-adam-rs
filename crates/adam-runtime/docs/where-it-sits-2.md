# Where it sits (2)

`SessionConfig` (ADR 0054) is the set of options a round of a session narrows the folder with. It is
`#[non_exhaustive]`, serialises camelCase (the wire's `start.config` and the journal's header), and
`SessionBounds::admit` checks each option against the bounds. **`SessionConfig` is `PartialEq`, not
`Eq`**: its `temperature` is an `f32`, and a float has no total equality. `SessionHeader` and
`SessionEditRequest`, which carry a config, are `PartialEq` too. `admit` checks a temperature's
*shape* only; the range is a fact of the alias's profile and is refused at the next model call.
`sessionSend` is the person's boolean switch on a session's `session_send` tool (session messaging,
card C11): `false` refuses, absent and `true` allow it. `admit` does not range a boolean, and
`SessionPatch` does not carry it, so an edit cannot change it — it is set when the session starts.

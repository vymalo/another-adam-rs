# Session configuration

`SessionConfig` (ADR 0054) holds the options a round of a session narrows the folder with. It is `#[non_exhaustive]`
and serialises camelCase (the wire's `start.config` and the journal's header). `SessionBounds::admit` checks each
option against the bounds.

**It is `PartialEq`, not `Eq`**: `temperature` is an `f32`. `SessionHeader` and `SessionEditRequest`, which carry a
config, are `PartialEq` too. `admit` checks a temperature's shape only. The alias's profile gives the range, refused
at the next model call.

`sessionSend` is the person's switch on a session's `session_send` tool: `false` refuses, absent and `true` allow.
`admit` does not range a boolean, and `SessionPatch` does not carry it, so an edit cannot change it. It is set at
start. Test: `a_session_send_switch_round_trips_as_camel_case`.

# Testing: the fault cases

Part of [faults on the wire and kills](faults-on-the-wire-and-kills.md).

| Test | Fault | What must hold |
|---|---|---|
| `a_request_cut_...` | connection reset on the way to the server | the state before the call; the retry applies once |
| `a_reply_cut_...` | connection dies on the way back: a lost acknowledgement | before or after, never a third; a retry with the write key changes nothing |
| `a_reply_cut_at_every_offset_of_a_commit_...` | one commit's reply cut every 8 bytes (MongoDB: between its commands) | no head without its body, no blob without its commit |
| `a_journal_put_cut_..._leaves_no_entry` | the same, for a run that does not exist | no entry without its run; the retry answers `NotFound` |
| `a_stall_...`, `a_hung_connection_...` | reply held past 300 ms, or swallowed and the connection closed | before or after; the next call works |
| `acknowledged_writes_survive_a_server_kill` | database container `SIGKILL`ed, then started | every acknowledged write is there; a call while down fails retryable |
| `a_killed_client_leaves_the_state_before_or_after` | a child doing commits is `SIGKILL`ed | the last acknowledged version, or the next, whole |
| PostgreSQL: `a_backend_terminated_...`, `a_statement_that_waits_past_the_statement_timeout_...` | `pg_terminate_backend` during a lock wait; a lock held past `statement_timeout` | the state before; a retryable error; the pool works again |

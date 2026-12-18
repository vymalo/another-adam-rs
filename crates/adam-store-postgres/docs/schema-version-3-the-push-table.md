# Schema version 3: the push table

`connect` builds a pool of 16 (`from_settings` takes the host's numbers, 2 to 65535) and
`connect_with_pool_size` from its argument; `from_pool` uses the pool you pass. The pool is **per
process**: N replicas open up to N × the size against one server. **One is refused, not accepted**:
a one-connection pool serializes every store call behind whichever query is running, and a
migration holds its connection for the length of the schema check, so a healthy process could not
answer. The `adam-notify-postgres` listener now opens its own connection and does not take one from
the pool, but the floor stays: two is one for a long statement and one for everything else, and the
default leaves room for concurrency. A value that is not an integer in range fails the connect with
`InvalidInput`; it never falls back to 16 silently.

## Schema version 3: the push table

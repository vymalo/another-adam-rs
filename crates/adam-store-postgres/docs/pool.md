# PostgreSQL store: the pool

`connect` builds a pool of 16. `from_settings` takes the host's numbers, 2 to 65535. `from_pool` uses yours.

The pool is **per process**: N replicas open up to N times the size against one server.

**A pool of one is refused.** It serializes every store call behind the running query, and a migration holds its
connection for the whole schema check, so a healthy process could not answer. Two is one connection for a long
statement and one for the rest. The `adam-notify-postgres` listener opens its own connection and takes none from the
pool.

A value that is not an integer in range fails the connect with `InvalidInput`. It never falls back to 16 silently.

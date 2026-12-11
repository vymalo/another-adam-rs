#!/bin/sh
# The Postgres store behind PgBouncer in transaction mode (ADR 0092): starts PgBouncer in front of
# the server named by ADAM_TEST_POSTGRES_URL, then runs `crates/adam-store-postgres/tests/pooler.rs`
# through it. CI calls this script (the `postgres-pooler` job); run it locally the same way.
#
# Needs: the server's URL in ADAM_TEST_POSTGRES_URL (host and port are read from it), and
# PgBouncer 1.21 or later on PATH (`apt-get install pgbouncer`). `max_prepared_statements` arrived
# in 1.21 and the store prepares its statements.
set -eu
: "${ADAM_TEST_POSTGRES_URL:?set ADAM_TEST_POSTGRES_URL to the server itself}"
listen_port=${POOLER_PORT:-6432}

if ! command -v pgbouncer >/dev/null 2>&1; then
  echo "pgbouncer is not installed (apt-get install pgbouncer)" >&2
  exit 1
fi
version=$(pgbouncer --version | sed -n 's/^PgBouncer \([0-9]*\.[0-9]*\).*/\1/p' | head -1)
echo "PgBouncer $version"
[ "$(printf '%s\n1.21\n' "$version" | sort -V | head -1)" = 1.21 ] || {
  echo "PgBouncer $version is older than 1.21" >&2
  exit 1
}

# postgres://user:password@host:port/db: clients reach the pooler on trust, and the pooler logs in to
# the server with the password from the URL, which it reads from its auth file. With an empty
# password there, a server that asks for one (CI's, by scram-sha-256) refuses every backend login.
rest=${ADAM_TEST_POSTGRES_URL#*://}
hostport=${rest#*@}
hostport=${hostport%%/*}
host=${hostport%%:*}
port=${hostport#*:}
[ "$port" = "$hostport" ] && port=5432
db=${rest##*/}
db=${db%%\?*}
cred=${rest%%@*}
[ "$cred" = "$rest" ] && cred=postgres
user=${cred%%:*}
password=
case $cred in *:*) password=${cred#*:} ;; esac

dir=$(mktemp -d)
trap 'if [ -f "$dir/pgbouncer.pid" ]; then kill "$(cat "$dir/pgbouncer.pid")" 2>/dev/null || true; fi; rm -rf "$dir"' EXIT
printf '"%s" "%s"\n' "$user" "$password" >"$dir/userlist.txt"
cat >"$dir/pgbouncer.ini" <<INI
[databases]
* = host=$host port=$port
[pgbouncer]
listen_addr = 127.0.0.1
listen_port = $listen_port
auth_type = trust
auth_file = $dir/userlist.txt
pool_mode = transaction
max_prepared_statements = 200
max_client_conn = 1000
default_pool_size = 5
max_db_connections = 40
unix_socket_dir =
logfile = $dir/pgbouncer.log
pidfile = $dir/pgbouncer.pid
INI
pgbouncer -d "$dir/pgbouncer.ini"
ready=0
for _ in $(seq 1 30); do
  if pg_isready -h 127.0.0.1 -p "$listen_port" >/dev/null 2>&1; then ready=1; break; fi
  sleep 1
done
[ "$ready" = 1 ] || { cat "$dir/pgbouncer.log" >&2; echo "PgBouncer did not start" >&2; exit 1; }

# The same server, by the pooler: user and database as in the direct URL.
export ADAM_TEST_POOLER_URL="postgres://$cred@127.0.0.1:$listen_port/$db"
export ADAM_TEST_REQUIRE_DB=1
cargo test -p adam-store-postgres --locked --test pooler

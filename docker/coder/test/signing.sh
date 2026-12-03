# shellcheck shell=sh disable=SC2034
# Sourced by container-smoke.sh and agent-smoke.sh: what a signed image needs to start.
#
# The coder image is built twice (docker/coder/Dockerfile, build argument SIGNING): the plain one does not
# sign model calls and refuses any TURN_SIGNING_* / RUN_CERT_* setting; the signed one (`coder-signed`) signs
# every model call and refuses to start with no signing source. The image says which it is in the label
# dev.vymalo.adam.signing. For a signed image, `signing_prepare` makes a throwaway Ed25519 turn key (the
# process's key, the simplest of the two sources) and sets `signing_args`, the docker arguments that mount it
# and name it. For the plain image `signing_args` stays empty, so the same scripts serve both.
#
#   . "$here/signing.sh"; signing_prepare "$image"; docker run ... $signing_args ...; signing_cleanup
#
# `signing_args` is meant to be word-split: it holds no space inside a word.

signing=false
signing_args=""
signing_dir=""

signing_prepare() {
  signing=$(docker inspect --format '{{ index .Config.Labels "dev.vymalo.adam.signing" }}' "$1" 2>/dev/null || true)
  if [ "$signing" = true ]; then
    signing_dir=$(mktemp -d)
    openssl genpkey -algorithm ed25519 -out "$signing_dir/turn.pem" 2>/dev/null
    # The container runs as uid 10001: the key is a throwaway, so it may be world-readable.
    chmod 0755 "$signing_dir"
    chmod 0644 "$signing_dir/turn.pem"
    signing_args="-v $signing_dir:/run/turn:ro -e TURN_SIGNING_KEY_FILE=/run/turn/turn.pem"
    echo "signed image: the smoke test runs it with a throwaway turn key"
  else
    signing=false
  fi
}

signing_cleanup() {
  if [ -n "$signing_dir" ]; then rm -rf "$signing_dir"; fi
}

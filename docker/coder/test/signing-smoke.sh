#!/bin/sh
# The signing rule of the build, shown on the image (ADR 0068, ADR 0086; Rule 4, fail closed both ways).
#
#   signing-smoke.sh <image>
#
# The coder image comes in two builds. The plain one (ghcr.io/vymalo/another-adam-rs/coder) does not sign:
# given a TURN_SIGNING_* or RUN_CERT_* setting it exits 78 naming the setting and pointing at the signed
# image, and it never ignores one. The signed one (.../coder-signed, label dev.vymalo.adam.signing=true)
# signs every model call: with no signing source it exits 78, with two (a turn key and a run certificate
# issuer) it exits 78, and with exactly one it passes the configuration (the container smoke tests start it).
# Needs docker; no network and no database (the binary refuses before it opens either).
set -eu

if [ "$#" -ne 1 ]; then
  echo "usage: $0 <image>" >&2
  exit 2
fi
image=$1
fail=0
ok() { echo "ok   $1"; }
bad() { echo "FAIL $1"; fail=1; }

signing=$(docker inspect --format '{{ index .Config.Labels "dev.vymalo.adam.signing" }}' "$image")

# `run <expected message> -e NAME=value ... -- <binary>`: the exit code is 78 and the output says the message.
refuses() {
  want=$1
  shift
  binary=adam-coder
  case "$*" in *adam-agent*) binary=adam-agent ;; esac
  code=0
  out=$(docker run --rm --network none --entrypoint tini "$@" 2>&1) || code=$?
  if [ "$code" = 78 ]; then ok "$binary exits 78 ($want)"; else bad "$binary exits $code, want 78 ($want): $out"; fi
  case "$out" in
    *"$want"*) ok "it says: $want" ;;
    *) bad "its failure does not say '$want': $out" ;;
  esac
}

if [ "$signing" = true ]; then
  echo "signed image"
  refuses "no signing source is configured" "$image" -- adam-coder
  refuses "no signing source is configured" -e ROLE=worker "$image" -- adam-coder
  refuses "TURN_SIGNING_KEY_FILE and RUN_CERT_ISSUER are both set" \
    -e TURN_SIGNING_KEY_FILE=/nope -e RUN_CERT_ISSUER=broker "$image" -- adam-coder
  # A control plane calls no model: two sources are refused there too.
  refuses "TURN_SIGNING_KEY_FILE and RUN_CERT_ISSUER are both set" \
    -e ROLE=control-plane -e TURN_SIGNING_KEY_FILE=/nope -e RUN_CERT_ISSUER=broker "$image" -- adam-agent
else
  echo "plain image"
  for setting in TURN_SIGNING_KEY_FILE TURN_SIGNING_KEY_ID TURN_VERIFY_KEYS_FILE RUN_CERT_ISSUER RUN_CERT_ISSUER_URL RUN_CERT_TOKEN_FILE; do
    refuses "$setting" -e "$setting=/nope" "$image" -- adam-coder
    refuses "this build does not sign model calls" -e "$setting=/nope" "$image" -- adam-agent
  done
  refuses "coder-signed" -e TURN_SIGNING_KEY_FILE=/nope "$image" -- adam-coder
  # A control plane is refused too: the chart sets the key on every role.
  refuses "this build does not sign model calls" -e ROLE=control-plane -e TURN_SIGNING_KEY_FILE=/nope "$image" -- adam-coder
fi

if [ "$fail" -eq 0 ]; then echo "signing smoke passed"; else echo "signing smoke FAILED"; exit 1; fi

#!/bin/sh
# The workspace image the coder pins must be signed by the workflow that built it. A pin of an unsigned image
# is a pull the cluster would accept and nothing could trace (#870 pinned one). POSIX sh.
#
#   sh tools/verify-workspace-signature.sh [VALUES_FILE [DOCKERFILE]]
#
# The digest is read from deploy/coder/values.yaml (`workspace.image`), the one place that holds it; it is not
# repeated here. The tag of docker/coder/Dockerfile (`ARG WORKSPACE_TAG`) must be the values file's tag: the two
# move together. Then `cosign verify` runs on `repository@digest` with the keyless identity of the signing
# workflow. Needs cosign 2 or later on PATH and network access to ghcr.io and the Sigstore public good instance.
# CI calls this script (the `workspace-signature` job of ci.yml).
set -eu

root=$(CDPATH='' cd -- "$(dirname -- "$0")/.." && pwd)
values=${1:-$root/deploy/coder/values.yaml}
dockerfile=${2:-$root/docker/coder/Dockerfile}

REPOSITORY=ghcr.io/vymalo/another-agentic-images/workspace
IDENTITY=https://github.com/vymalo/another-agentic-images/.github/workflows/workspace.yml@refs/heads/main
ISSUER=https://token.actions.githubusercontent.com

command -v cosign >/dev/null 2>&1 || { echo "cosign is not installed." >&2; exit 1; }

# The `tag:` and `digest:` lines of the image block whose `repository:` is the workspace image.
read_field() {
  awk -v repo="$REPOSITORY" -v field="$1" '
    $1 == "repository:" { inblock = ($2 == repo); next }
    inblock && $1 == field ":" { print $2; exit }
  ' "$values"
}
tag=$(read_field tag)
digest=$(read_field digest)

[ -n "$tag" ] || { echo "no tag for $REPOSITORY in $values" >&2; exit 1; }
case $digest in
  sha256:????????????????????????????????????????????????????????????????) ;;
  *) echo "no sha256 digest for $REPOSITORY in $values (got '${digest}')" >&2; exit 1 ;;
esac

docker_tag=$(sed -n 's/^ARG WORKSPACE_TAG=//p' "$dockerfile")
if [ "$docker_tag" != "$tag" ]; then
  echo "WORKSPACE_TAG in $dockerfile is '$docker_tag' but $values pins '$tag': move both together." >&2
  exit 1
fi

echo "verifying $REPOSITORY:$tag@$digest"
cosign verify \
  --certificate-identity "$IDENTITY" \
  --certificate-oidc-issuer "$ISSUER" \
  "$REPOSITORY@$digest" > /dev/null
echo "signed by $IDENTITY"

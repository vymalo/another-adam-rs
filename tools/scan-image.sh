#!/usr/bin/env sh
# The image scan CI runs: Trivy on a built image, before it is tagged or signed. A fixable HIGH or CRITICAL finding
# fails it. POSIX sh.
#
#   sh tools/scan-image.sh IMAGE.tar   an image saved with `docker save`
#   sh tools/scan-image.sh REF         an image Trivy can pull anonymously, for example a published one
#
# Trivy is the pinned release binary, checked against the release's sha256, not a third-party action. The table is
# printed and, on GitHub Actions, written to the job summary. The ignore list is .trivyignore at the repository root: one
# CVE per line, each with its reason and an `exp:` date; tools/check-trivyignore.sh runs first, warns 30 days before an
# entry expires and fails on an expired one. Change the pin here only: coder.yml, agent.yml and
# release.yml call this script.
set -eu

TRIVY_VERSION=0.70.0
# The sha256 of each archive, from the release's trivy_${TRIVY_VERSION}_checksums.txt.
TRIVY_SHA256_AMD64=8b4376d5d6befe5c24d503f10ff136d9e0c49f9127a4279fd110b727929a5aa9
TRIVY_SHA256_ARM64=2f6bb988b553a1bbac6bdd1ce890f5e412439564e17522b88a4541b4f364fc8d

[ $# -eq 1 ] || { echo "usage: sh tools/scan-image.sh IMAGE.tar|REF" >&2; exit 2; }
target=$1

# The ignore list's expiry check: a `::warning` 30 days ahead, a failure once an entry has expired.
sh "$(dirname "$0")/check-trivyignore.sh"

if command -v trivy >/dev/null 2>&1 && [ "$(trivy --version | sed -n 1p)" = "Version: ${TRIVY_VERSION}" ]; then
  :
else
  case "$(uname -s)-$(uname -m)" in
    Linux-x86_64) asset=Linux-64bit sha=${TRIVY_SHA256_AMD64} ;;
    Linux-aarch64 | Linux-arm64) asset=Linux-ARM64 sha=${TRIVY_SHA256_ARM64} ;;
    *) echo "Install Trivy ${TRIVY_VERSION} (https://trivy.dev), or run this on Linux." >&2; exit 1 ;;
  esac
  command -v curl >/dev/null 2>&1 || { echo "curl is not installed." >&2; exit 1; }
  dir="${RUNNER_TEMP:-${TMPDIR:-/tmp}}/trivy-${TRIVY_VERSION}"
  mkdir -p "${dir}"
  echo "==> Install Trivy ${TRIVY_VERSION}"
  curl -sSfL -o "${dir}/trivy.tar.gz" \
    "https://github.com/aquasecurity/trivy/releases/download/v${TRIVY_VERSION}/trivy_${TRIVY_VERSION}_${asset}.tar.gz"
  echo "${sha}  ${dir}/trivy.tar.gz" | sha256sum -c -
  tar -xzf "${dir}/trivy.tar.gz" -C "${dir}" trivy
  PATH="${dir}:${PATH}"
fi

case "${target}" in
  *.tar) source_args="--input ${target}" ;;
  *) source_args=${target} ;;
esac

echo "==> Trivy: fixable HIGH and CRITICAL vulnerabilities in ${target##*/}"
report=$(mktemp)
ignorefile="$(cd "$(dirname "$0")/.." && pwd)/.trivyignore"
status=0
# shellcheck disable=SC2086
trivy image --skip-version-check --scanners vuln --ignore-unfixed --severity HIGH,CRITICAL --exit-code 1 \
  --ignorefile "${ignorefile}" --format table --output "${report}" ${source_args} || status=$?
cat "${report}"
if [ -n "${GITHUB_STEP_SUMMARY:-}" ]; then
  {
    echo "### Trivy ${TRIVY_VERSION}: fixable HIGH and CRITICAL vulnerabilities in ${target##*/}"
    echo
    if [ "${status}" -eq 0 ]; then echo "None found."; else echo "The scan failed (exit ${status})."; fi
    echo
    echo '```text'
    cat "${report}"
    echo '```'
  } >> "${GITHUB_STEP_SUMMARY}"
fi
exit "${status}"

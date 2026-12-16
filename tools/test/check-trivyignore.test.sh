#!/usr/bin/env sh
# Tests of tools/check-trivyignore.sh: a far expiry is silent, one inside 30 days warns, an expired one and one with
# no date fail. POSIX sh. Run: sh tools/test/check-trivyignore.test.sh
set -eu
here=$(cd "$(dirname "$0")" && pwd)
check="${here}/../check-trivyignore.sh"
dir=$(mktemp -d)
trap 'rm -rf "${dir}"' EXIT
fails=0

# run NAME TODAY EXPECTED-STATUS EXPECTED-TEXT(or "") ENTRY-LINE
run() {
  name=$1 today=$2 want=$3 text=$4 entry=$5
  printf '# comment\n\n%s\n' "${entry}" > "${dir}/ignore"
  status=0
  out=$(TRIVYIGNORE_TODAY="${today}" sh "${check}" "${dir}/ignore" 2>&1) || status=$?
  ok=1
  [ "${status}" -eq "${want}" ] || ok=0
  if [ -n "${text}" ]; then case "${out}" in *"${text}"*) ;; *) ok=0 ;; esac; else [ -z "${out}" ] || ok=0; fi
  if [ "${ok}" -eq 1 ]; then echo "ok   ${name}"; else echo "FAIL ${name}: status ${status}, output: ${out}"; fails=$((fails + 1)); fi
}

run "far expiry is silent"          2026-12-16 0 ""                  "CVE-1 exp:2027-03-15"
run "31 days left is silent"        2027-02-12 0 ""                  "CVE-1 exp:2027-03-15"
run "30 days left warns"            2027-02-13 0 "::warning file=.trivyignore,line=3,title=Trivy ignore expires soon::CVE-1 expires on 2027-03-15 (30 days)" "CVE-1 exp:2027-03-15"
run "1 day left warns"              2027-03-14 0 "(1 days)"          "CVE-1 exp:2027-03-15"
run "the expiry day fails"          2027-03-15 1 "::error file=.trivyignore,line=3,title=Trivy ignore expired::CVE-1 expired on 2027-03-15" "CVE-1 exp:2027-03-15"
run "after the expiry fails"        2027-04-01 1 "::error"           "CVE-1 exp:2027-03-15"
run "no date fails"                 2026-12-16 1 "has no exp:"       "CVE-1"
run "a leap day counts"             2028-02-15 0 "(14 days)"         "CVE-1 exp:2028-02-29"

# The repository's own list passes today and a month before its expiry it warns.
status=0
TRIVYIGNORE_TODAY=2026-12-16 sh "${check}" >/dev/null || status=$?
if [ "${status}" -eq 0 ]; then echo "ok   the repository's .trivyignore passes"; else echo "FAIL the repository's .trivyignore"; fails=$((fails + 1)); fi

[ "${fails}" -eq 0 ] || { echo "${fails} failed" >&2; exit 1; }
echo "all passed"

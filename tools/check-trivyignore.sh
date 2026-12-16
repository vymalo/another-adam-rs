#!/usr/bin/env sh
# The expiry check of .trivyignore, run by tools/scan-image.sh before it scans. POSIX sh.
#
#   sh tools/check-trivyignore.sh [FILE]   FILE defaults to .trivyignore at the repository root
#
# Each entry is `ID exp:YYYY-MM-DD`. An entry that expires within 30 days prints a GitHub `::warning` annotation, so the
# reminder shows on the run before the finding fails the scan again. An entry that has expired, or has no `exp:` date,
# prints `::error` and fails the check. The day in `exp:` is the day the entry stops applying, as in Trivy.
# TRIVYIGNORE_TODAY (YYYY-MM-DD) replaces today's date, for tests.
set -eu

file=${1:-"$(cd "$(dirname "$0")/.." && pwd)/.trivyignore"}
today=${TRIVYIGNORE_TODAY:-$(date -u +%Y-%m-%d)}
[ -f "${file}" ] || { echo "check-trivyignore: ${file} not found" >&2; exit 2; }

awk -v today="${today}" -v window=30 '
  # Days since 1970-01-01 of a YYYY-MM-DD date (the civil-date algorithm), so no `date -d` is needed.
  function days(s,   y, m, d, era, yoe, doy, doe) {
    y = substr(s, 1, 4) + 0; m = substr(s, 6, 2) + 0; d = substr(s, 9, 2) + 0
    if (m <= 2) y--
    era = int(y / 400)
    yoe = y - era * 400
    doy = int((153 * (m + (m > 2 ? -3 : 9)) + 2) / 5) + d - 1
    doe = yoe * 365 + int(yoe / 4) - int(yoe / 100) + doy
    return era * 146097 + doe - 719468
  }
  BEGIN { now = days(today); bad = 0 }
  /^[[:space:]]*(#|$)/ { next }
  {
    id = $1; until = ""
    for (i = 2; i <= NF; i++) if ($i ~ /^exp:[0-9][0-9][0-9][0-9]-[0-9][0-9]-[0-9][0-9]$/) until = substr($i, 5)
    if (until == "") {
      printf "::error file=.trivyignore,line=%d,title=Trivy ignore without expiry::%s has no exp:YYYY-MM-DD date\n", NR, id
      bad = 1; next
    }
    left = days(until) - now
    if (left <= 0) {
      printf "::error file=.trivyignore,line=%d,title=Trivy ignore expired::%s expired on %s: drop the entry or renew it with a new date and reason\n", NR, id, until
      bad = 1
    } else if (left <= window) {
      printf "::warning file=.trivyignore,line=%d,title=Trivy ignore expires soon::%s expires on %s (%d days): re-check it, then drop or renew the entry\n", NR, id, until, left
    }
  }
  END { exit bad }
' "${file}"

#!/bin/sh
# Tells whether a finished run failed only because GitHub had no machine free:
# it cancels a job that has waited 15 minutes for one, most often a Mac.
# scripts/ci-no-runner.sh <run id>
# Exits 0 if so and it is worth another try, 1 if not, 2 if GitHub did not say.
set -eu
repo="${GITHUB_REPOSITORY:-odexion/ztorrent}"
run="repos/$repo/actions/runs/$1"

attempt=$(gh api "$run" --jq .run_attempt) || exit 2
[ "$attempt" -lt "${MAX_ATTEMPTS:-10}" ] || exit 1

jobs=$(gh api "$run/jobs?per_page=100" \
  --jq '.jobs[] | select(.conclusion != "success" and .conclusion != "skipped") | "\(.id) \(.conclusion) \(.runner_id // 0)"') || exit 2
[ -n "$jobs" ] || exit 1

# One job that failed for any other reason is for a person to look at. So is a
# run somebody cancelled, which only the message tells apart.
echo "$jobs" | while read -r id conclusion runner; do
  [ "$conclusion $runner" = 'cancelled 0' ] || exit 1
  notes=$(gh api "repos/$repo/check-runs/$id/annotations" --jq '.[].message') || exit 2
  case "$notes" in *'not acquired by Runner'*) ;; *) exit 1 ;; esac
done

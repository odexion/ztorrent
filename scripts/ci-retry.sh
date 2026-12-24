#!/bin/sh
# Re-runs the jobs of a run that GitHub had no machine for, until they have had
# one. Leaves any other failure alone: scripts/ci-retry.sh <run id>
set -eu
here=$(dirname "$0")
repo="${GITHUB_REPOSITORY:-odexion/ztorrent}"

while :; do
  state=$(gh api "repos/$repo/actions/runs/$1" --jq '"\(.status) \(.conclusion)"') || state=unknown
  case "$state" in
    'completed success') echo 'passed'; exit 0 ;;
    completed*)
      why=0
      sh "$here/ci-no-runner.sh" "$1" || why=$?
      case "$why" in
        0) echo 'no machine was free: re-running those jobs'
          gh run rerun "$1" --failed --repo "$repo" || true ;;
        1) echo 'failed for another reason, or too many times: leaving it'; exit 0 ;;
      esac ;;
  esac
  sleep "${POLL_SECONDS:-60}"
done

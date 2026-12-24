#!/bin/sh
# Prints the id of main's successful native.yml run for a commit, waiting for it
# if it is still going. A release tag publishes the installers that run built and
# tested, instead of building everything again: scripts/ci-main-run.sh <sha>
set -eu
here=$(dirname "$0")
sha="$1"
repo="${GITHUB_REPOSITORY:-odexion/ztorrent}"
tries="${WAIT_MINUTES:-180}"
unseen=0

while :; do
  # Only a push to main counts: nobody else's run can stand in for it.
  found=$(gh api "repos/$repo/actions/workflows/native.yml/runs?head_sha=$sha&branch=main&event=push&per_page=1" \
    --jq '.workflow_runs[] | "\(.id) \(.status) \(.conclusion) \(.html_url)"') || found=''
  # shellcheck disable=SC2086
  set -- $found
  case "${2:-none} ${3:-}" in
    'completed success') echo "$1"; exit 0 ;;
    completed*)
      # retry.yml re-runs the jobs GitHub had no machine for: keep waiting.
      why=0
      sh "$here/ci-no-runner.sh" "$1" || why=$?
      if [ "$why" = 1 ]; then
        echo "main's build of $sha ended as $3: $4" >&2
        echo 'Re-run its failed jobs, and once it passes, re-run this job.' >&2
        exit 1
      fi ;;
  esac
  tries=$((tries - 1))
  [ -n "$found" ] || unseen=$((unseen + 1))
  if [ "$unseen" -ge 5 ]; then
    echo "main has no build of $sha. Push the commit to main before its tag." >&2
    exit 1
  fi
  if [ "$tries" -le 0 ]; then
    echo "main's build of $sha is taking too long. Re-run this job once it has passed." >&2
    exit 1
  fi
  echo "waiting for main's build of $sha (${2:-not started})" >&2
  sleep 60
done

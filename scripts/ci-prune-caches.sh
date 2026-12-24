#!/bin/sh
# Deletes main's build caches that a newer one has replaced. GitHub keeps 10 GB
# for a repository and drops whatever goes over, which was often a cache still in
# use: that job then compiled every dependency again. --dry-run only lists them.
set -eu
repo="${GITHUB_REPOSITORY:-odexion/ztorrent}"

# A key is a job's name and then one or more hashes. Newest first, the first of
# each name is the one in use.
gh api "repos/$repo/actions/caches?ref=refs/heads/main&per_page=100&sort=created_at&direction=desc" \
  --jq '.actions_caches[] | "\(.id) \(.key)"' |
  sed -E 's/(-([0-9a-f]{8}|[0-9a-f]{40}|[0-9a-f]{64}))+$//' |
  awk 'seen[$2]++' |
  while read -r id name; do
    echo "replaced: $id $name"
    [ "${1:-}" = --dry-run ] || gh api -X DELETE "repos/$repo/actions/caches/$id" || true
  done

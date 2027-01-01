#!/usr/bin/env bash
#
# cleanup-artifacts.sh — prune old Actions artifacts to stay under the
# Actions artifact storage quota (500 MB on public repositories).
#
# Lists repository artifacts via the GitHub REST API, keeps the newest N,
# and deletes the rest (already-expired artifacts are always deleted).
#
# Authentication:
#   Uses the GITHUB_TOKEN environment variable (e.g. the automatic
#   ${{ secrets.GITHUB_TOKEN }} in CI, or a PAT locally). The token is
#   never printed to the logs.
#
# Usage:
#   GITHUB_TOKEN=... scripts/cleanup-artifacts.sh [--keep N] [--repo owner/name] [--dry-run]
#
# Options:
#   --keep N        Keep the N most recent artifacts (default: 5).
#   --repo OWNER/REPO  Repository slug (default: $GITHUB_REPOSITORY).
#   --dry-run       List what would be deleted without deleting anything.
#   --help, -h      Show this help message.
#
set -euo pipefail

KEEP=5
REPO="${GITHUB_REPOSITORY:-}"
DRY_RUN=0
API_BASE="${GITHUB_API_BASE:-https://api.github.com}"

usage() {
  cat <<'EOF'
cleanup-artifacts.sh — prune old GitHub Actions artifacts.

Requires GITHUB_TOKEN in the environment (never printed to the logs).

Options:
  --keep N            Keep the N newest artifacts (default 5).
  --repo OWNER/REPO   Repository slug (default: $GITHUB_REPOSITORY).
  --dry-run           Show what would be deleted; do not delete.
  --help, -h          Show this help.
EOF
}

while [ $# -gt 0 ]; do
  case "$1" in
    --keep) KEEP="${2:-}"; shift 2 ;;
    --repo) REPO="${2:-}"; shift 2 ;;
    --dry-run) DRY_RUN=1; shift ;;
    --help|-h) usage; exit 0 ;;
    *) echo "Unknown argument: $1" >&2; usage; exit 2 ;;
  esac
done

case "$KEEP" in
  *[!0-9]*) echo "--keep must be a non-negative integer: $KEEP" >&2; exit 2 ;;
esac

if [ -z "$REPO" ]; then
  echo "Repository not provided: set GITHUB_REPOSITORY or pass --repo OWNER/REPO." >&2
  exit 2
fi

if [ -z "${GITHUB_TOKEN:-}" ]; then
  echo "GITHUB_TOKEN is not set. Provide a token with repo scope; it is never logged." >&2
  exit 2
fi

# $1 = REST path; outputs the response body.
api_get() {
  local path="$1"
  curl --fail --silent --show-error \
    -H "Authorization: Bearer $GITHUB_TOKEN" \
    -H "Accept: application/vnd.github+json" \
    -H "X-Git-Api-Version: 2022-11-28" \
    "$API_BASE$path"
}

api_delete() {
  local path="$1"
  curl --fail --silent --show-error --output /dev/null \
    -X DELETE \
    -H "Authorization: Bearer $GITHUB_TOKEN" \
    -H "Accept: application/vnd.github+json" \
    -H "X-Git-Api-Version: 2022-11-28" \
    "$API_BASE$path"
}

# Fetch all artifacts (REST returns at most 100 per page).
fetch_all_artifacts() {
  local page=1 body
  while :; do
    body="$(api_get "/repos/$REPO/actions/artifacts?per_page=100&page=$page")"
    echo "$body" | jq -c '.artifacts'
    local count
    count="$(echo "$body" | jq '.artifacts | length')"
    [ "$count" -eq 100 ] || break
    page=$((page + 1))
  done | jq -s 'add // []'
}

mapfile -t ARTIFACTS < <(fetch_all_artifacts | jq -rc '.[] | [.id, .name, .size_in_bytes, .created_at, (.expired // false)] | @tsv')

if [ "${#ARTIFACTS[@]}" -eq 0 ]; then
  echo "[cleanup] No artifacts found for $REPO."
  exit 0
fi

# Sort newest-first by created_at.
mapfile -t ARTIFACTS < <(printf '%s\n' "${ARTIFACTS[@]}" | sort -t $'\t' -k4 -r)

TOTAL_BYTES=0
DELETE_IDS=()
idx=0
for row in "${ARTIFACTS[@]}"; do
  idx=$((idx + 1))
  IFS=$'\t' read -r id name size created expired <<< "$row"
  TOTAL_BYTES=$((TOTAL_BYTES + size))
  if [ "$expired" = "true" ]; then
    DELETE_IDS+=("$id|$name|expired")
  elif [ "$idx" -gt "$KEEP" ]; then
    DELETE_IDS+=("$id|$name|older-than-keep")
  fi
done

TOTAL_MB="$(awk -v b="$TOTAL_BYTES" 'BEGIN { printf "%.2f", b / 1024 / 1024 }')"
echo "[cleanup] $REPO: ${#ARTIFACTS[@]} artifact(s), $TOTAL_MB MB total; keeping newest $KEEP."

if [ "${#DELETE_IDS[@]}" -eq 0 ]; then
  echo "[cleanup] Nothing to delete."
  exit 0
fi

for entry in "${DELETE_IDS[@]}"; do
  IFS='|' read -r id name reason <<< "$entry"
  if [ "$DRY_RUN" -eq 1 ]; then
    echo "[cleanup][dry-run] would delete $id ($name, $reason)"
  else
    echo "[cleanup] deleting $id ($name, $reason) ..."
    api_delete "/repos/$REPO/actions/artifacts/$id"
  fi
done

if [ "$DRY_RUN" -eq 1 ]; then
  echo "[cleanup][dry-run] ${#DELETE_IDS[@]} artifact(s) would be deleted."
else
  echo "[cleanup] Done: ${#DELETE_IDS[@]} artifact(s) deleted."
fi

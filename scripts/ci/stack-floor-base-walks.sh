#!/usr/bin/env bash
# stack-floor-base-walks.sh <sha> <out.json> — fetch the stack-floor walks a
# SUCCESSFUL merge-queue `gate` run recorded for commit <sha> (the
# `stack-floor-walks` artifact, written by `stack-floor-drift.py --walks-out`)
# into <out.json>; exit 1, writing nothing, on any doubt.
#
# GitHub #8247. The merge queue's stack-floor drift step fails a group whose
# walk passes the rise band. A per-cycle-bound row drifts with main's own
# merges, so the group that crosses the band is often ejected for main's drift
# rather than its own. Main is rebase-merged, so `merge_group.base_sha` is the
# very commit an earlier queue run verified, and that run's walks are main's.
# With them, a red row says how much of its rise is main's and how much the
# group's. The verdict does not change; this only feeds the diagnostic, so a
# missing run, artifact or token is a "no", never a failure.
#
# Needs GITHUB_REPOSITORY and a token (GITHUB_TOKEN or GH_TOKEN) with
# `actions: read`.
set -euo pipefail

sha="${1:?usage: stack-floor-base-walks.sh <sha> <out.json>}"
out="${2:?usage: stack-floor-base-walks.sh <sha> <out.json>}"
repo="${GITHUB_REPOSITORY:-}"
token="${GITHUB_TOKEN:-${GH_TOKEN:-}}"
[ -n "$repo" ] && [ -n "$token" ] || exit 1
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
api="${GITHUB_API_URL:-https://api.github.com}"

if ! url="$(bash "$here/green-gate-run.sh" "$sha" --event merge_group)"; then
    echo "no passing merge-queue gate run for $sha" >&2
    exit 1
fi
run="${url##*/}"
case "$run" in *[!0-9]* | "") exit 1 ;; esac

if ! json="$(curl -fsSL --max-time 30 \
        -H "Authorization: Bearer $token" \
        -H "Accept: application/vnd.github+json" \
        "$api/repos/$repo/actions/runs/$run/artifacts?name=stack-floor-walks&per_page=5")"; then
    exit 1
fi
if ! zip_url="$(python3 -c '
import json, sys
try:
    arts = json.load(sys.stdin).get("artifacts", [])
except ValueError:
    sys.exit(1)
for a in arts:
    if a.get("name") == "stack-floor-walks" and not a.get("expired") and a.get("archive_download_url"):
        print(a["archive_download_url"])
        sys.exit(0)
sys.exit(1)
' <<< "$json")"; then
    echo "run $url kept no stack-floor-walks artifact" >&2
    exit 1
fi

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
# The download redirects to blob storage; curl drops the Authorization header
# on a redirect to another host.
curl -fsSL --max-time 60 -H "Authorization: Bearer $token" -o "$tmp/a.zip" "$zip_url" || exit 1
python3 -I -c '
import json, sys, zipfile
with zipfile.ZipFile(sys.argv[1]) as z:
    data = json.loads(z.read("walks.json"))
if not isinstance(data.get("rows"), dict):
    sys.exit(1)
with open(sys.argv[2], "w", encoding="utf-8") as f:
    json.dump(data, f, indent=1, sort_keys=True)
' "$tmp/a.zip" "$out" || exit 1
echo "main's stack-floor walks for $sha, from $url"

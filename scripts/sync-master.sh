#!/usr/bin/env bash
# Keeps master the same on the Nostr (Grasp) remote and the GitHub mirror.
#
# Usage: scripts/sync-master.sh [--dry-run]
#
# Fetches both remotes and fast-forwards whichever master is behind. It never merges,
# rebases or force-pushes: when the two masters have diverged (something was merged on
# each side), it stops and says so, and the merge is done by hand.
# The local master is fast-forwarded too, when that is possible without touching work.
#
# Remotes: ALLOD_NOSTR_REMOTE (default origin, the canonical Nostr repository) and
# ALLOD_GITHUB_REMOTE (default github, the mirror).
set -euo pipefail

nostr=${ALLOD_NOSTR_REMOTE:-origin}
github=${ALLOD_GITHUB_REMOTE:-github}
branch=master
dry=
[ "${1:-}" = "--dry-run" ] && dry=1

run() {
	if [ -n "$dry" ]; then echo "would run: $*"; else "$@"; fi
}

git fetch --quiet "$nostr" "$branch"
n=$(git rev-parse "refs/remotes/$nostr/$branch")
git fetch --quiet "$github" "$branch"
g=$(git rev-parse "refs/remotes/$github/$branch")

short() { git rev-parse --short "$1"; }

if [ "$n" = "$g" ]; then
	echo "$branch in sync: $(short "$n")"
	tip=$n
elif git merge-base --is-ancestor "$g" "$n"; then
	echo "$github/$branch is behind $nostr/$branch ($(git rev-list --count "$g..$n") commits): pushing $(short "$n") to $github"
	run git push "$github" "$n:refs/heads/$branch"
	tip=$n
elif git merge-base --is-ancestor "$n" "$g"; then
	echo "$nostr/$branch is behind $github/$branch ($(git rev-list --count "$n..$g") commits): pushing $(short "$g") to $nostr"
	run git push "$nostr" "$g:refs/heads/$branch"
	tip=$g
else
	base=$(git merge-base "$n" "$g")
	echo "DIVERGED: $nostr/$branch $(short "$n") and $github/$branch $(short "$g") share $(short "$base")" >&2
	echo "  only on $nostr:" >&2
	git log --oneline "$g..$n" | sed 's/^/    /' >&2
	echo "  only on $github:" >&2
	git log --oneline "$n..$g" | sed 's/^/    /' >&2
	echo "Merge them on a local $branch, push to both, then run this again." >&2
	exit 1
fi

# Local master: fast-forward only, and leave it alone if it has commits of its own.
local_ref=$(git rev-parse --verify --quiet "refs/heads/$branch" || true)
if [ -z "$local_ref" ] || [ "$local_ref" = "$tip" ]; then
	exit 0
fi
if ! git merge-base --is-ancestor "$local_ref" "$tip"; then
	echo "local $branch has commits not on the remotes; left as is"
	exit 0
fi
if [ "$(git symbolic-ref --quiet --short HEAD || true)" = "$branch" ]; then
	if [ -n "$(git status --porcelain --untracked-files=no)" ]; then
		echo "local $branch is behind but has uncommitted changes; left as is"
		exit 0
	fi
	run git merge --quiet --ff-only "$tip"
else
	run git update-ref "refs/heads/$branch" "$tip" "$local_ref"
fi
echo "local $branch fast-forwarded to $(short "$tip")"

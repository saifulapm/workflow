#!/usr/bin/env bash
# Run every check (tests/checks.sh) on HEAD in a copy of its own, so edits,
# commits and merges go on in this checkout meanwhile.
#
#   bash tests/suite.sh
#
# The copy starts with clones of the checkout's packages and build folders,
# which take no room until a file changes, so the disk needs reflinks (btrfs).
# It is deleted at the end. Exits 2 when it does not start, else with the
# checks' own code; its last line names the commit, that code and the log.

# In braces, so bash reads the whole file before a merge can change it.
{
set -uo pipefail
cd -- "$(dirname -- "$0")/.." || exit 2
root=$PWD
cache=$HOME/.cache/workflow-suite
tree=$cache/tree
# By name, never every ignored folder: .claude/worktrees holds live worktrees.
seeds=(hubweb/node_modules hubweb/build hubweb/.cloudflare
	mem/target workflow/target hub/target hubpages/target hubweb/target)
room_gb=8

refuse() {
	printf 'suite: not started: %s\n' "$1" >&2
	exit 2
}
drop() {
	git worktree remove --force "$tree" 2>/dev/null
	rm -rf -- "$tree"
	git worktree prune
}

mkdir -p "$cache"
exec 9>>"$cache/lock"
flock -n 9 || refuse "a run is under way: pid $(cat "$cache/lock")"
echo $$ >"$cache/lock"

# A run killed outright leaves its copy, and maybe its checks in it.
for p in /proc/[0-9]*; do
	case $(readlink "$p/cwd" 2>/dev/null) in
	"$tree" | "$tree"/*) refuse "pid ${p#/proc/} still runs in the last run's copy, $tree" ;;
	esac
done

# The guard holds back a whole suite on a busy machine: ask it about one.
ask=$(jq -n --arg cwd "$root" '{hook_event_name: "PreToolUse", tool_name: "Bash",
	cwd: $cwd, tool_input: {command: "bash tests/run.sh"}}')
why=$(workflow guard bash <<<"$ask" 2>&1 >/dev/null) || refuse "$why"

free_kb=$(df -Pk "$cache" | awk 'NR == 2 { print $4 }')
[ "$free_kb" -ge $((room_gb * 1024 * 1024)) ] ||
	refuse "$(awk -v k="$free_kb" 'BEGIN { printf "%.1f", k / 1048576 }') GB free on $cache, $room_gb GB needed"

checks=
end() {
	[ -n "$checks" ] && kill -TERM -- "-$checks" 2>/dev/null && wait "$checks"
	drop
}
trap end EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP

sha=$(git rev-parse --short HEAD)
printf 'suite: testing %s\n' "$sha"
edited=$(git status --porcelain | wc -l)
[ "$edited" -eq 0 ] || printf 'suite: not tested, uncommitted files: %s\n' "$edited"

drop
git worktree add -q --detach "$tree" "$sha" || refuse "git made no copy at $tree"
for s in "${seeds[@]}"; do
	[ -e "$s" ] || continue
	cp -a --reflink=always "$s" "$tree/$s" || refuse "could not clone $s"
done

log=$cache/$(date +%Y%m%d-%H%M%S)-$sha.log
# A group of its own, so a stopped run takes its checks with it. Neither they
# nor a server they leave behind hold the lock.
(cd "$tree" && exec setsid bash tests/checks.sh) >"$log" 2>&1 9>&- &
checks=$!
wait "$checks"
code=$?
checks=

landed=$(git rev-list --count "$sha..HEAD")
mem log "suite trial: $sha exit $code, $SECONDS s, $landed landed" >/dev/null ||
	echo 'suite: mem did not keep this run' >&2
printf 'suite: %s exit %s, %s s, %s\n' "$sha" "$code" "$SECONDS" "$log"
exit "$code"
}

#!/usr/bin/env bash
# tests/suite.sh runs the checks on HEAD in a copy, while the checkout moves on.
#
# A throwaway repo holds the real suite.sh and tiny checks of its own, which
# run until $ctl/hold goes and exit with the code in $ctl/code. The guard reads
# a fake /proc, so the suite this file runs in does not hold the copy's back.

source "$(dirname -- "$0")/lib.sh"
t_init

export ctl=$T_TMP/ctl WORKFLOW_PROC=$T_TMP/proc
mkdir -p "$ctl" "$WORKFLOW_PROC"
echo 'MemAvailable: 9999999 kB' >"$WORKFLOW_PROC/meminfo"
echo 0 >"$ctl/code"
cache=$HOME/.cache/workflow-suite

# mem keeps the line it was given; df says what $ctl/df holds for the home
# disk; cp copies in full where the sandbox's disk has no reflinks.
rm "$T_TMP/bin/mem"
printf '#!/bin/sh\necho "$*" >>"$ctl/mem"\n' >"$T_TMP/bin/mem"
printf '#!/bin/sh\ncase "$*" in *.cache*) [ -e "$ctl/df" ] && exec cat "$ctl/df" ;; esac\nexec /usr/bin/df "$@"\n' >"$T_TMP/bin/df"
printf '#!/bin/sh\n[ "$2" = --reflink=always ] || exit 9\nexec /usr/bin/cp "$1" "$3" "$4"\n' >"$T_TMP/bin/cp"
chmod +x "$T_TMP/bin/mem" "$T_TMP/bin/df" "$T_TMP/bin/cp"

new_repo repo
repo=$PWD
mkdir -p tests mem
/usr/bin/cp "$TESTS_DIR/suite.sh" tests/suite.sh
echo 'bash tests/run.sh' >tests/checks.sh
cat >tests/run.sh <<'RUN'
echo "word: $(cat word)"
echo "seed: $(cat mem/target/built)"
[ -e .claude/worktrees ] && echo "worktrees came along"
echo $$ >"$ctl/pid"
touch "$ctl/started"
while [ -e "$ctl/hold" ]; do sleep 0.05; done
exit "$(cat "$ctl/code")"
RUN
echo first >word
echo mem >mem/README
printf 'target/\n.claude/\n' >.gitignore
git add . && git -c core.hooksPath=/dev/null commit -qm 'checks'
mkdir -p mem/target .claude/worktrees/live
echo clone >mem/target/built

commit() { git -c core.hooksPath=/dev/null commit -qam "$1"; }
start() { # start -- a held run in the background, once its checks run
	rm -f "$ctl/started"
	touch "$ctl/hold"
	bash tests/suite.sh >"$ctl/out" 2>&1 &
	suite=$!
	for _ in $(seq 1 200); do [ -e "$ctl/started" ] && return; sleep 0.05; done
}
finish() { rm -f "$ctl/hold"; wait "$suite"; RC=$?; OUT=$(cat "$ctl/out"); }
guard() { # guard <bash|edit> <cwd> <tool input> -- its exit code
	printf '{"hook_event_name":"PreToolUse","cwd":"%s","tool_input":%s}' "$2" "$3" |
		workflow guard "$1" >/dev/null 2>&1
	echo $?
}

# A run the checkout moves on under.
sha=$(git rev-parse --short HEAD)
echo edited >word
echo new >notes
start
is "$(guard edit "$repo" "{\"file_path\":\"$repo/word\"}")" 0 "an edit in the checkout passes the guard meanwhile"
is "$(guard bash "$repo" '{"command":"git merge topic"}')" 0 "a merge in the checkout passes the guard meanwhile"
is "$(guard edit "$cache/tree" "{\"file_path\":\"$cache/tree/word\"}")" 2 "an edit in the copy does not"
run bash tests/suite.sh
is "$RC" 2 "a second run does not start"
like "$OUT" "pid $suite\b" "and names the first one's pid"
commit 'landed meanwhile'
finish
is "$RC" 0 "checks that pass exit 0"
is "$(head -1 <<<"$OUT")" "suite: testing $sha" "the first line names the commit"
like "$OUT" '^suite: not tested, uncommitted files: 2$' "uncommitted files are counted"
last=$(tail -1 <<<"$OUT")
like "$last" "^suite: $sha exit 0, [0-9]+ s, $cache/.*\.log$" "the last line has the commit, the code, the time and the log"
log=$(cat "${last##* s, }")
like "$log" '^word: first$' "the checks read the commit, not the edit"
like "$log" '^seed: clone$' "the copy has the checkout's build folder"
unlike "$log" 'worktrees came along' "and not its worktrees"
like "$(cat "$ctl/mem")" "^log suite trial: $sha exit 0, [0-9]+ s, 1 landed$" "mem keeps the run and what landed meanwhile"
gone() {
	is "$([ -e "$cache/tree" ] && echo there)$(git worktree list | wc -l)" 1 "$1"
}
gone "the copy is gone after a pass"

echo 7 >"$ctl/code"
run bash tests/suite.sh
is "$RC" 7 "failed checks give their own exit code"
like "$(tail -1 <<<"$OUT")" ' exit 7, ' "and the last line says it"
gone "the copy is gone after a failure"
echo 0 >"$ctl/code"

start
kill -TERM "$suite"
wait "$suite"
gone "the copy is gone after a stopped run"
if kill -0 "$(cat "$ctl/pid")" 2>/dev/null; then notok "and its checks stopped with it"; else ok "and its checks stopped with it"; fi
rm -f "$ctl/hold"

# Killed outright, the script leaves its copy, with the checks still in it.
start
kill -KILL "$suite"
wait "$suite" 2>/dev/null
run timeout 10 bash tests/suite.sh
is "$RC" 2 "a copy whose checks still run is left alone"
like "$OUT" 'still runs in' "and the refusal says so"
rm -f "$ctl/hold"
for _ in $(seq 1 100); do
	run bash tests/suite.sh
	[ "$RC" -eq 2 ] || break
	sleep 0.1
done
is "$RC" 0 "once they end, the next run replaces the copy"
gone "and leaves none"

# No room.
printf 'Filesystem 1024-blocks Used Available Capacity Mounted\nx 9 9 5242880 9%% /\n' >"$ctl/df"
run bash tests/suite.sh
is "$RC" 2 "under 8 GB free it does not start"
like "$OUT" '5\.0 GB free' "and says what is free"
rm "$ctl/df"

mkdir "$WORKFLOW_PROC/4242"
printf 'bash\0tests/run.sh\0' >"$WORKFLOW_PROC/4242/cmdline"
ln -s "$T_TMP" "$WORKFLOW_PROC/4242/cwd"
run bash tests/suite.sh
is "$RC" 2 "beside another project's whole suite it does not start"
like "$OUT" 'one already runs: pid 4242' "and names it"
gone "a run that did not start leaves no copy"

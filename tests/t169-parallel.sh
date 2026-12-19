#!/usr/bin/env bash
# Three milestones of one parallel project build at the same time on two
# devices and all land on origin's main, through the real workflow, mem and
# git. Two clones of one bare origin, each with a home of its own, are the
# devices; they share one mem store, as machines do once a sync has run. Only
# amx is a fake: it lists the agents it was asked to start.
source "$(dirname -- "$0")/lib.sh"
t_init
export MEM_NOTIFY_CMD=true

write_exec "$T_TMP/bin/amx" <<'EOF'
#!/bin/sh
case "$1" in
ls) printf '['; paste -sd, "$HOME/agents" 2>/dev/null; printf ']' ;;
new) # --name <project>-<milestone>
	printf '{"id":"%s","state":"working","task":"/goal Milestone %s of shop is landed."}\n' \
		"$3" "${3#shop-}" >>"$HOME/agents"
	;;
*) exit 2 ;;
esac
EOF
export WORKFLOW_AMX=$T_TMP/bin/amx

# go reads the room this machine has left; the sandbox has plenty.
write_exec "$T_TMP/bin/df" <<'EOF'
#!/bin/sh
echo 'Filesystem 1024-blocks Used Available Capacity Mounted on'
echo '/dev/sda1 485673984 337363468 143408308 71% /home'
EOF
mkdir -p "$T_TMP/proc"
echo 'MemAvailable: 33554432 kB' >"$T_TMP/proc/meminfo"
export WORKFLOW_DF=$T_TMP/bin/df WORKFLOW_PROC=$T_TMP/proc

# on <device> <command...> -- in that device's home, as a session an agent
# drives, with the store the machines share.
on() {
	local home=$T_TMP/$1
	(
		export WORKFLOW_MACHINE=$1 HOME=$home WORKFLOW_AGENT=1
		export XDG_CACHE_HOME=$home/.cache XDG_STATE_HOME=$home/.local/state XDG_CONFIG_HOME=$home/.config
		shift
		"$@"
	)
}
# in_run <device> <milestone> <command...> -- as that milestone's orchestrator.
in_run() {
	local device=$1 slug=$2
	shift 2
	(
		cd "$T_TMP/$device/.cache/shop-$slug/tree" || exit 1
		export MEM_PROJECT=shop MEM_MILESTONE=$slug AMX_ID=shop-$slug
		on "$device" "$@"
	)
}
origin() { git -C "$T_TMP/origin.git" "$@"; }
claims() { origin for-each-ref --format='%(refname:short)' refs/heads/claim | paste -sd' '; }

# --- one project, two clones -------------------------------------------------
git init -q --bare "$T_TMP/origin.git"
new_repo nuc/shop
git remote add origin "$T_TMP/origin.git"
git push -q origin main
mkdir -p "$T_TMP/mini"
git clone -q "$T_TMP/origin.git" "$T_TMP/mini/shop"
{
	on nuc mem log 'a project'
	on nuc mem project set parallel on
	on nuc mem project set verify 'test -f README.md'
	printf '# roadmap: shop\n\n- [ ] m1-a One\n- [ ] m1-b Two\n- [ ] m2-a Three\n- [ ] m3-a Four  [after: m1-a, m2-a]\n' |
		on nuc mem roadmap --stdin
	on nuc mem roadmap --status approved
} >"$T_TMP/before.log" 2>&1 || notok "the project is ready" "$(cat "$T_TMP/before.log")"

# --- three starts ------------------------------------------------------------
cd "$T_TMP" || exit 1
is "$(cd nuc/shop && on nuc workflow go shop)" shop-m1-a "the first go takes the first ready milestone"
run on nuc workflow go shop
is "$RC" 2 "a second one on the device is refused"
like "$OUT" 'm1-a' "and the refusal names the one that runs"
is "$(on nuc workflow go shop --beside)" shop-m2-a "--beside takes one of another group"
is "$(cd mini/shop && on mini workflow go shop)" shop-m1-b "the other device takes the one that is left"
is "$(on nuc "$WORKFLOW_AMX" ls | jq length)" 2 "amx lists two orchestrators on the first device"
is "$(claims)" "claim/shop-m1-a claim/shop-m1-b claim/shop-m2-a" "each is claimed on origin"
is "$(on nuc mem projects --json | jq -c '[.projects[0].runners[] | [.milestone, .machine]]')" \
	'[["m1-a","nuc"],["m1-b","mini"],["m2-a","nuc"]]' "mem lists each runner with its machine"
is "$(git -C nuc/shop branch --show-current)" main "the main checkout stays on main"

# --- each builds on its own --------------------------------------------------
build() { # build <device> <milestone>
	printf '# plan: %s\n\n- [ ] t1 Build %s\n' "$2" "$2" | in_run "$1" "$2" mem plan --stdin
	in_run "$1" "$2" bash -c 'echo built >"$MEM_MILESTONE.txt" && git add . &&
		git -c core.hooksPath=/dev/null commit -qm "Build $MEM_MILESTONE" &&
		mem log "walked $MEM_MILESTONE at $(git rev-parse HEAD)"' >/dev/null
	in_run "$1" "$2" git -c core.hooksPath="$HOOKS" push -q origin "cloud/shop-$2"
	is "$?" 0 "$2 pushes its branch from $1"
}
build nuc m1-a
build mini m1-b
build nuc m2-a
in_run nuc m1-a mem plan --tick t1 >/dev/null
like "$(in_run nuc m1-a mem plan)" '^- \[x\] t1 Build m1-a' "a milestone ticks its own checklist"
like "$(in_run mini m1-b mem plan)" '^- \[ \] t1 Build m1-b' "and leaves the other's open"
in_run nuc m1-a mem handoff --set 'parked: waits on an answer' >/dev/null
in_run mini m1-b mem handoff --set 'Next: m1-b lands' >/dev/null
is "$(in_run nuc m1-a mem handoff | sed '/^$/d')" 'parked: waits on an answer' "each reads its own handoff"
is "$(in_run mini m1-b mem handoff | sed '/^$/d')" 'Next: m1-b lands' "each reads its own handoff, the other too"

# --- one walks and lands at a time -------------------------------------------
is "$(in_run mini m1-b workflow turn take)" "turn: yours" "the first to ask has the walk turn"
run in_run nuc m2-a workflow turn take
is "$RC" 3 "the second waits for it"
like "$OUT" '^turn: held by mini shop-m1-b' "and reads who holds it"
run in_run nuc m1-a workflow land
is "$RC" 2 "a landing without the turn is refused"
like "$OUT" 'take the turn first: held by mini shop-m1-b' "and says whose it is"
is "$(origin log --format=%s main | paste -sd,)" seed "main stays as it was"
# Saiful's yes to free a turn is for the one he was asked about.
free() { # free <sha> -- the push the page gives for it
	in_run nuc m1-a env WORKFLOW_ALLOW_PUSH=1 git -c core.hooksPath="$HOOKS" push -q \
		--force-with-lease=refs/heads/turn/shop:"$1" origin :refs/heads/turn/shop 2>/dev/null
}
asked=$(origin rev-parse refs/heads/turn/shop)
is "$(in_run mini m1-b workflow turn give)" "turn: given up" "the holder gives it up"
in_run mini m1-b workflow turn take >/dev/null
if free "$asked"; then notok "a turn taken since is not freed" "it is gone"; else ok "a turn taken since is not freed"; fi
free "$(origin rev-parse refs/heads/turn/shop)"
is "$?" 0 "the one he was asked about is"

# --- two land as soon as each has the turn, then the third --------------------
land() { # land <device> <milestone> -- no hub runs here, so it asks until the turn is free
	in_run "$1" "$2" bash -c 'until workflow turn take; [ $? != 3 ]; do sleep 0.2; done; workflow land'
}
mkdir -p nuc/.cache/shop-m1-a && echo 'step 1' >nuc/.cache/shop-m1-a/walk.log
land nuc m1-a >"$T_TMP/land-a.log" 2>&1 &
a=$!
land mini m1-b >"$T_TMP/land-b.log" 2>&1 &
b=$!
wait "$a"
is "$?" 0 "m1-a lands" || cat "$T_TMP/land-a.log"
wait "$b"
is "$?" 0 "m1-b lands before or after it" || cat "$T_TMP/land-b.log"
like "$(cat "$T_TMP/land-a.log")" '^landed: m1-a of shop' "land says what landed"
# m1-a may land before it or after, so m3-a may still wait on that one too.
like "$(cat "$T_TMP/land-b.log")" 'nothing ready: m3-a waits on (m1-a, )?m2-a$' "and what the rest waits on"
is "$(in_run nuc m2-a workflow turn take)" "turn: yours" "the turn is free once they landed"
run in_run nuc m2-a workflow land
is "$RC" 0 "m2-a lands after them"
like "$OUT" 'shop-m3-a' "and starts the milestone that waited on it"

is "$(origin log --format=%s main | sort | paste -sd,)" 'Build m1-a,Build m1-b,Build m2-a,seed' \
	"main holds each milestone's commit, and no claim's"
is "$(origin rev-list --merges --count main)" 0 "with no merge commit"
is "$(on nuc mem roadmap --project shop | grep -c '^- \[x\]')" 3 "the roadmap shows the three ticked"
is "$(claims)" "claim/shop-m3-a" "their claims are gone"
is "$(on nuc mem projects --json | jq -c '[.projects[0].runners[].milestone]')" '["m3-a"]' "and their runners"
for gone in nuc/.cache/shop-m1-a nuc/.cache/shop-m2-a mini/.cache/shop-m1-b; do
	if [ -e "$gone/tree" ]; then notok "$gone holds no worktree" "$(ls "$gone")"; else ok "$gone holds no worktree"; fi
done
is "$(cat nuc/.cache/shop-m1-a/walk.log)" 'step 1' "the walk's log stays"

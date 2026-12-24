#!/usr/bin/env bash
# One orchestrator is started on a group of milestones with `workflow go
# --wide`, builds each on a branch of its own and lands all three with one
# landing, through the real workflow, mem and git: the real mem keeps the
# setting, lists one runner for each milestone, reads `[solo]` on a roadmap
# line, tells the group's milestones apart by MEM_MILESTONE and keeps the
# lines the landing reads. Only amx is a fake: it lists the agents it was
# asked to start, each with the goal it was given.
source "$(dirname -- "$0")/lib.sh"
t_init
export MEM_NOTIFY_CMD=true

write_exec "$T_TMP/bin/amx" <<'EOF'
#!/bin/sh
case "$1" in
ls) printf '['; paste -sd, "$HOME/agents" 2>/dev/null; printf ']' ;;
new) # --name <project>-<milestone> ... /goal <the goal>
	name=$3
	for word; do case $word in "/goal "*) goal=${word%% Follow*} ;; esac; done
	printf '{"id":"%s","state":"working","task":"%s"}\n' "$name" "$goal" >>"$HOME/agents"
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

export WORKFLOW_MACHINE=nuc HOME=$T_TMP/nuc WORKFLOW_AGENT=1
export XDG_CACHE_HOME=$HOME/.cache XDG_STATE_HOME=$HOME/.local/state XDG_CONFIG_HOME=$HOME/.config
# in_run <command...> -- as the group's one orchestrator, which has no
# MEM_MILESTONE, standing in the first milestone's folder.
in_run() {
	(
		cd "$HOME/.cache/shop-m1-a/tree" || exit 1
		export MEM_PROJECT=shop AMX_ID=shop-m1-a
		"$@"
	)
}
claims() { git -C "$T_TMP/origin.git" for-each-ref --format='%(refname:short)' refs/heads/claim | paste -sd' '; }
row() { mem projects --json | jq -c ".projects[0] | $1"; }

git init -q --bare "$T_TMP/origin.git"
new_repo nuc/shop
git remote add origin "$T_TMP/origin.git"
git push -q origin main
{
	mem log 'a project'
	mem project set verify 'test -f README.md'
	mem roadmap --stdin <<'EOF'
# roadmap: shop

- [ ] m1-a One
- [ ] m2-a Two
- [ ] m1-b Three  [after: m1-a]
- [ ] m2-b Take cards  [solo]
- [ ] m3-a Five  [after: m1-b]  [solo]
EOF
	mem roadmap --status approved
} >"$T_TMP/before.log" 2>&1 || notok "the project is ready" "$(cat "$T_TMP/before.log")"

# --- one start ---------------------------------------------------------------
run workflow go shop --wide
is "$RC" 2 "a project not set parallel is refused"
like "$OUT" 'mem project set parallel on' "and told how to be"
mem project set parallel on >/dev/null
is "$(row .wide)" false "nothing is wide before the first group"
is "$(workflow go shop --wide)" shop-m1-a "one agent is started"
is "$(claims)" "claim/shop-m1-a claim/shop-m1-b claim/shop-m2-a" "each of its milestones is claimed, no solo one"
is "$(row '[.runners[] | [.milestone, .id]]')" \
	'[["m1-a","shop-m1-a"],["m1-b","shop-m1-a"],["m2-a","shop-m1-a"]]' "mem lists one runner for each"
is "$(row .wide)" true "and keeps the setting"
like "$(jq -r .task "$HOME/agents")" 'Milestones m1-a, m1-b, m2-a of shop are landed' "the goal names them in order"
run workflow go shop
is "$RC" 2 "a second start beside it is refused"
like "$OUT" 'shop-m1-a runs m1-a, m1-b, m2-a' "and names what runs"

# --- each is built on a branch of its own --------------------------------------
trunk=$HOME/.cache/shop-m1-a/tree
builder() { echo "$HOME/shop/.claude/worktrees/agent-$1"; }
build() { # build <milestone> -- in its builder's folder, cut from the trunk as it is now
	git -C "$trunk" worktree add -q -b "worktree-agent-$1" "$(builder "$1")" HEAD
	printf '# plan: %s\n\n- [ ] t1 Build %s\n' "$1" "$1" | in_run env MEM_MILESTONE="$1" mem plan --stdin >/dev/null
	is "$(in_run env MEM_MILESTONE="$1" mem plan | head -1)" "# plan: $1" "mem keeps a checklist for $1"
	echo built >"$(builder "$1")/$1.txt"
	git -C "$(builder "$1")" add .
	git -C "$(builder "$1")" -c core.hooksPath=/dev/null commit -qm "Build $1"
	in_run env MEM_MILESTONE="$1" mem plan --tick t1 >/dev/null
}
merge() { # merge <milestone> -- onto the trunk, with the line the landing reads
	local from
	from=$(git -C "$trunk" rev-parse HEAD)
	git -C "$(builder "$1")" -c core.hooksPath=/dev/null rebase -q cloud/shop-m1-a
	in_run git merge -q --ff-only "worktree-agent-$1"
	in_run mem log "reviewed $1 at $(git -C "$trunk" rev-parse HEAD)" >/dev/null
	in_run mem log "merged $1 at $(git -C "$trunk" rev-parse HEAD) from $from" >/dev/null
}
build m1-a
build m2-a
merge m1-a
in_run workflow turn take >/dev/null
run in_run workflow land
is "$RC" 1 "a landing with two members not merged is refused"
like "$OUT" 'm1-b' "and names one"
is "$(claims)" "claim/shop-m1-a claim/shop-m1-b claim/shop-m2-a" "with every claim kept"
build m1-b
is "$(cat "$(builder m1-b)/m1-a.txt")" built "the one that waits starts from the other's commits"
merge m2-a
merge m1-b

# --- one landing ---------------------------------------------------------------
write_exec "$T_TMP/origin.git/hooks/post-receive" <<EOF
#!/bin/sh
grep refs/heads/main >>"$T_TMP/pushes"
exit 0
EOF
walked=$(git -C "$trunk" rev-parse HEAD)
for slug in m1-a m2-a; do in_run mem log "walked $slug at $walked" >/dev/null; done
run in_run workflow land
is "$RC" 1 "a landing with one member not walked is refused"
like "$OUT" 'no walk line for m1-b' "and names it"
is "$(cat "$T_TMP/pushes" 2>/dev/null)" "" "nothing was pushed"
in_run mem log "walked m1-b at $walked" >/dev/null
in_run workflow turn take >/dev/null
run in_run workflow land
is "$RC" 0 "the group lands" || echo "$OUT"
for slug in m1-a m2-a m1-b; do like "$OUT" "^landed: $slug of shop" "$slug landed"; done
is "$(grep -c . "$T_TMP/pushes")" 1 "main was pushed once"
is "$(git -C "$T_TMP/origin.git" ls-tree --name-only main | grep -E '^m' | paste -sd' ')" "m1-a.txt m1-b.txt m2-a.txt" \
	"with the work of all three"

# --- the next start, with no flag --------------------------------------------
like "$OUT" 'shop-m2-b' "the landing starts the next milestone"
is "$(claims)" "claim/shop-m2-b" "a solo milestone takes no other with it"
is "$(mem roadmap --project shop | grep -c '^- \[x\]')" 3 "the roadmap shows the three ticked"
mem project unset wide --project shop >/dev/null
is "$(row .wide)" false "the setting lasts until it is unset"

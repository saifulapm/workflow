#!/usr/bin/env bash
# One orchestrator is started on a group of milestones with `workflow go
# --wide` and lands two of them, through the real workflow, mem and git: the
# real mem keeps the setting, lists one runner for each milestone, reads
# `[solo]` on a roadmap line, and tells the group's milestones apart by the
# folder a call stands in. Only amx is a fake: it lists the agents it was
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
# in_run <milestone> <command...> -- as the group's one orchestrator, which
# has no MEM_MILESTONE, standing in that milestone's folder.
in_run() {
	(
		cd "$HOME/.cache/shop-$1/tree" || exit 1
		shift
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

# --- the group lands one by one ----------------------------------------------
build() { # build <milestone>
	printf '# plan: %s\n\n- [ ] t1 Build %s\n' "$1" "$1" | in_run "$1" mem plan --stdin
	is "$(in_run "$1" mem plan | head -1)" "# plan: $1" "mem reads $1 off its folder"
	# shellcheck disable=SC2016
	in_run "$1" env slug="$1" bash -c 'echo built >"$slug.txt" && git add . &&
		git -c core.hooksPath=/dev/null commit -qm "Build $slug" &&
		mem log "walked $slug at $(git rev-parse HEAD)"' >/dev/null
	in_run "$1" git -c core.hooksPath="$HOOKS" push -q origin "cloud/shop-$1"
	in_run "$1" workflow turn take >/dev/null
	run in_run "$1" workflow land
	is "$RC" 0 "$1 lands" || echo "$OUT"
}
build m1-a
like "$OUT" 'goes on with m1-b, m2-a' "its orchestrator goes on with the rest"
is "$(claims)" "claim/shop-m1-b claim/shop-m2-a" "only its own claim is gone"
is "$(row '[.runners[].milestone]')" '["m1-b","m2-a"]' "and its own runner"
for slug in m1-b m2-a; do
	git -C "$HOME/shop" fetch -q origin
	git -C "$HOME/shop" worktree add -q -b "cloud/shop-$slug" "$HOME/.cache/shop-$slug/tree" origin/main
	build "$slug"
done

# --- the next start, with no flag --------------------------------------------
like "$OUT" 'shop-m2-b' "the last landing starts the next milestone"
is "$(claims)" "claim/shop-m2-b" "a solo milestone takes no other with it"
is "$(mem roadmap --project shop | grep -c '^- \[x\]')" 3 "the roadmap shows the three ticked"
mem project unset wide --project shop >/dev/null
is "$(row .wide)" false "the setting lasts until it is unset"

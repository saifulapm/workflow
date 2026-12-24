#!/usr/bin/env bash
# Each command line the orchestrate skill gives runs the way the skill says.
# parallel.md's run in a milestone's worktree of a parallel project, and
# wide.md's in the worktree a group of milestones is built from.
#
# The lines are read off the pages, in their order, and run in one fresh
# sandbox: workflow's own project with checks-next as the milestone, origins
# that are bare repositories, and a fake amx. Only the <placeholders> are
# filled in, so a new line with one this file does not know is red until it
# has a value: a line runs here before an orchestrator runs it.
#
# Three went out wrong: `workflow watch` was started on a walk.log no walker
# had written, `workflow release` was in no skill at all, and the first real
# run of touched-tests printed nearly every test. cloud.md is left out: its
# lines need a thread and a device.
source "$(dirname -- "$0")/lib.sh"
t_init
export MEM_NOTIFY_CMD=true AMX_ID=workflow-checks-next WORKFLOW_AMX=$T_TMP/bin/amx

# Stands in for amx: it lists no agent, stops this one, and refuses any
# other call.
write_exec "$T_TMP/bin/amx" <<'EOF'
#!/bin/sh
case "$*" in
'ls --json') echo '[]' ;;
'new --name '*) echo "$*" >>"${0%/*}/amx.new" ;;
"stop --force $AMX_ID") ;;
*) echo "amx: unexpected $*" >&2; exit 2 ;;
esac
EOF

# go reads the room this machine has left; the sandbox has plenty.
write_exec "$T_TMP/bin/df" <<'EOF'
#!/bin/sh
echo 'Filesystem 1024-blocks Used Available Capacity Mounted on'
echo '/dev/sda1 485673984 337363468 143408308 71% /home'
EOF
mkdir -p "$T_TMP/proc"
echo 'MemAvailable: 33554432 kB' >"$T_TMP/proc/meminfo"
export WORKFLOW_DF=$T_TMP/bin/df WORKFLOW_PROC=$T_TMP/proc WORKFLOW_QUOTA=true

# --- what stands before an orchestrator starts ------------------------------
slug=checks-next
heading='2026-12-18: a lesson of the scratch store'
new_repo workflow
repo=$PWD
git init -q --bare "$T_TMP/origin.git"
git remote add origin "$T_TMP/origin.git"
mkdir src tests
echo 'const f = ["To ship"];' >src/filters.ts
echo 'expect(f).toEqual(["To ship"]);' >tests/filters.test.ts
git add .
git -c core.hooksPath=/dev/null commit -qm 'Filters'
git push -q origin main

export WORKFLOW_DOTFILES=$T_TMP/dotfiles
git init -q --bare "$T_TMP/dots.git"
git clone -q "$T_TMP/dots.git" "$WORKFLOW_DOTFILES" 2>/dev/null
cat >"$WORKFLOW_DOTFILES/versions.toml" <<EOF
[[pin]]
name = "workflow"
version = "0123456789abcdef0123456789abcdef01234567"
url = "file://$T_TMP/{version}.tar.gz"
sha256 = "$(printf '1%.0s' {1..64})"
EOF
git -C "$WORKFLOW_DOTFILES" add .
git -C "$WORKFLOW_DOTFILES" -c core.hooksPath=/dev/null commit -qm 'Pins'
git -C "$WORKFLOW_DOTFILES" push -q origin HEAD:main

{
	mem log 'flake: tests/a.sh failed then passed at an older commit'
	mem handoff --set 'Next: checks-next.'
	printf '# Lessons\n\n## %s\nCheck: unenforced, so a task: a test.\n' "$heading" |
		mem wiki lessons --stdin --note 'a lesson'
	printf '# Spec\n\n## Checks\n\nThe Checks.\n' | mem wiki spec --stdin --note 'the spec'
	printf '# plan: %s\n\n### 1. A Check\nCheck: a test.\nAfter: none\n' $slug | mem plan $slug --stdin
	printf '# roadmap: scratch\n\n- [ ] %s The Checks\n      Show: run them\n' $slug | mem roadmap --stdin
	mem roadmap --status approved
	printf '# plan: %s\n\n- [ ] t1 A Check\n' $slug | mem plan --stdin
} >"$T_TMP/before.log" 2>&1 || notok "the sandbox is ready" "$(cat "$T_TMP/before.log")"

# --- the lines ---------------------------------------------------------------
# One `<how>\t<line>` each: `run` for a command, `watch` for one whose paths
# its paragraph gives, `name` for a mention such as `mem log`.
lines() {
	python3 - "$1" <<'PY'
import re, sys
NAMES = {"mem finding add", "mem ask --for saiful", "mem ask --for human", 'git -C "$w"'}
for para in re.split(r"\n\s*\n", open(sys.argv[1]).read()):
    rows = para.split("\n")
    shown = [r for r in rows if re.match(r"\s{4,}((MEM_MILESTONE=\S+ )?(workflow|mem|amx|git|while) |w=)", r)]
    for row in shown:
        print("run\t" + re.sub(r"\s{2,}#.*$", "", row.strip()))
    prose = " ".join(" ".join(r for r in rows if r not in shown).split())
    for m in re.finditer(r"`((?:workflow|mem|amx|git) [^`]+)`", prose):
        line = m.group(1)
        if line.startswith("workflow watch ") and "<" not in line:
            # Its paths are the paragraph's, before the line: each `~/...`,
            # made first only where the text says Make.
            paths = re.findall(r"(Make )?`(~/[^`]+)`", prose[: m.start()])
            print("\t".join(["watch", line] + [made + p for made, p in paths]))
        elif line in NAMES or (len(line.split()) == 2 and line != "mem questions"):
            print("name\t" + line)
        else:
            print("run\t" + line)
PY
}

d=$T_TMP/scratch
w=$repo/.claude/worktrees/agent-1
mkdir -p "$d"
export d w
before=$(git rev-parse HEAD)
base='' finding='' trunk=main name=agent-1 from=$before wide=

# fill <line> -- the line with its placeholders filled in; one with no value
# here becomes `NO-VALUE(<x>)`.
fill() {
	local line=$1 id=$finding
	case "$line" in
	'mem plan --tick '*) id=t1 ;;
	# The skill cuts these two short: the text, and the two lines above it.
	'mem finding add --milestone <slug> --step flake') line+=' "<finding>"' ;;
	'mem --project workflow wiki lessons ...') line='mem --project workflow wiki lessons' ;;
	esac
	python3 - "$line" "$id" "$slug" "$(git -C "$repo" rev-parse HEAD)" "$before" "$heading" "$base" "$d" \
		"$trunk" "$name" "$from" <<'PY'
import re, sys
line, id, slug, sha, before, heading, base, d, trunk, name, start = sys.argv[1:]
known = {
    "id": id, "slug": slug, "milestone": slug, "sha": sha, "commit": sha, "name": name, "from": start,
    "the commit before its first": sha, "its last": sha,
    "the sha before the wave": before, "its heading": heading, "base": base, "n": "1",
    "finding id": id, "accepted": "1", "total": "1", "real": "1", "all": "1",
    "its output file": d + "/agent.output", "project": "workflow", "trunk": trunk,
    "path": ".", "machine": "nuc", "run": "workflow-m2-a",
}
words = {"what and why", "task", "what landed, in one line", "test file", "question", "a", "b",
         "finding", "file:line", "why", "next milestone", "the numbers", "the lesson", "text",
         "where you stopped, the question id, how to resume",
         "why, the question id, its branch, how to resume", "why no step reaches it"}
line = line.replace("<slug>#<section>", "spec#checks").replace("--quiet 10m", "--quiet 1s")
def value(m):
    x = m.group(1)
    return known.get(x, "some words" if x in words else f"NO-VALUE({x})")
# `< "$d/l.md"` is an input file, no placeholder.
print(re.sub(r"<([a-z][^<>]*)>", value, line))
PY
}

# ready <line> -- what the orchestrator has done by the time it runs a line.
ready() {
	case "$1" in
	'mem plan --stdin '*) printf '# plan: %s\n\n- [ ] t1 A Check\n' $slug >"$d/checklist.md" ;;
	'git diff <trunk>...'*)
		# A subagent's commit, in the worktree the hook made it.
		printf '{"name":"agent-1","cwd":"%s"}' "$repo" | workflow worktree create
		sed -i 's/To ship/Ready/' "$w/src/filters.ts"
		git -C "$w" -c core.hooksPath=/dev/null commit -qam 'Say Ready'
		;;
	'workflow watch --quiet 10m <'*)
		echo started >"$d/transcript"
		ln -sf "$d/transcript" "$d/agent.output"
		;;
	'mem evidence cat '* | 'mem finding close '*)
		echo png >"$d/shot.png"
		mem finding add --milestone $slug --step 1 'a word is cut' --evidence "$d/shot.png"
		finding=$(mem finding list --open --json | jq -r '.items[0].short_id')
		;;
	'mem ask --for saiful "<slug> polish'*) cp "$d/before-1.png" "$d/before-2.png" ;;
	'mem evidence add '*) echo png >after-1.png ;;
	# A rebase stopped halfway, as a conflict leaves it.
	'git rebase --abort') git rebase -q --exec false HEAD~1 ;;
	# The page gives the turn up for a park; this run goes on to land.
	'workflow land') workflow turn take ;;
	'workflow release --milestone '*) echo archive >"$T_TMP/$(git rev-parse HEAD).tar.gz" ;;
	'mem wiki lessons --stdin '*) base=$(mem wiki lessons 2>&1 >/dev/null | sed -n 's/.*--base \([0-9a-f]*\).*/\1/p') ;;
	esac >/dev/null 2>&1
}

# The same for a group: w1-b is built and lands, w1-a waits for an answer, w2-a
# waits on w1-a, and w3-a has to run alone.
ready_wide() {
	slug=w1-b
	case "$1" in
	'mem roadmap --stdin '*) sed -i '/w3-a/s/$/  [solo]/' "$d/roadmap.md" ;;
	'workflow claim give '*)
		if grep -q '"claim/workflow-w3-a"' <<<"$(claimed)"; then slug=w3-a; else slug=w2-a; fi
		;;
	'MEM_MILESTONE=<slug> mem plan --stdin '*) printf '# plan: w1-b\n\n- [ ] t1 It says To ship\n' >"$d/checklist.md" ;;
	'mem log "built '*)
		printf '{"name":"%s","cwd":"%s"}' "$name" "$repo" | workflow worktree create
		sed -i 's/Ready/To ship/' "$main/.claude/worktrees/$name/src/filters.ts"
		git -C "$main/.claude/worktrees/$name" -c core.hooksPath=/dev/null commit -qam 'Say To ship'
		;;
	'workflow turn verify') workflow turn take ;;
	'MEM_MILESTONE=<slug> mem handoff --set "parked: '*) slug=w1-a ;;
	esac >/dev/null 2>&1
}
claimed() { git -C "$main" ls-remote origin 'refs/heads/claim/*' | sed 's|.*refs/heads/\(.*\)|"\1"|'; }

run_line() { # run_line <how> <line> [path...]
	local how=$1 line=$2 cmd p path
	shift 2
	cd "$repo" || return
	if [ "$wide" ]; then ready_wide "$line"; else ready "$line"; fi
	cmd=$(fill "$line")
	if [[ $cmd == *NO-VALUE* ]]; then
		notok "runs: $line" "give its placeholder a value in fill: $cmd"
		return
	fi
	for p in "$@"; do
		path=${p#Make }
		path=$HOME${path#\~}
		path=${path//<project>/workflow}
		path=${path//<milestone>/$slug}
		[ "$p" = "${p#Make }" ] || mkdir -p "$path"
		cmd+=" $path"
	done
	[ "$how" = watch ] && [ $# = 0 ] && cmd+=' ""'
	[[ $line == 'w='* ]] && cmd+=' && cd "$w"' # it names the worktree
	OUT=$(timeout 60 bash -o pipefail -c "$cmd" 2>&1 </dev/null)
	RC=$?
	if [ "$RC" = 0 ]; then ok "runs: $line"; else notok "runs: $line" "exit $RC from: $cmd
$OUT"; fi
}

ran=0
run_pages() { # run_pages <page>... -- each line of the pages, in order
while IFS=$'\t' read -r -u 3 how line rest; do
	case "$how $line" in
	name*) continue ;;
	# It runs while the worktree stands, and git removed it two lines up.
	'run git -C "$w" status '*) continue ;;
	# Either this or the walk line above it, and release reads which.
	'run mem log "no walk: '*) continue ;;
	esac
	IFS=$'\t' read -r -a paths <<<"$rest"
	run_line "$how" "$line" "${paths[@]}"
	ran=$((ran + 1))
	case "$line" in
	'workflow touched-tests '*) is "$OUT" tests/filters.test.ts "touched-tests names the one test the wave can break" ;;
	'workflow turn take') is "$OUT" "turn: yours" "the first milestone to ask has the turn" ;;
	'workflow turn give') is "$OUT" "turn: given up" "a run that parks gives it up" ;;
	'workflow land') [ "$wide" ] && continue
		like "$OUT" "^landed: $slug of workflow" "land puts the milestone on main"
		like "$(cat "$T_TMP/bin/amx.new")" 'workflow-m2-a .*"MEM_MILESTONE":"m2-a"' "and starts the next one"
		if [ -e "$repo" ]; then notok "land takes the worktree away" "$repo stands"; else ok "land takes the worktree away"; fi
		repo=$main
		;;
	'workflow release '*) like "$OUT" "^released $slug: " "the release pushes and pins" ;;
	esac
done 3< <(for page in "$@"; do lines "$WF_ROOT/skills/orchestrate/$page.md"; done)
}
run_pages SKILL polish
[ "$ran" -gt 50 ] && ok "the pages gave their lines" || notok "the pages gave their lines" "only $ran ran"

# --- a milestone of a parallel project ---------------------------------------
main=$repo
cd "$main" || exit 1
{
	mem project set parallel on
	mem project set verify true
	printf '# roadmap: scratch\n\n- [ ] m1-a One\n- [ ] m2-a Two  [after: m1-a]\n' | mem roadmap --stdin
	mem roadmap --status approved
	git push -q origin HEAD:main
	WORKFLOW_MACHINE=nuc workflow go workflow
} >"$T_TMP/parallel.log" 2>&1 || notok "go starts the milestone" "$(cat "$T_TMP/parallel.log")"
slug=m1-a
repo=$HOME/.cache/workflow-$slug/tree
export MEM_MILESTONE=$slug MEM_PROJECT=workflow WORKFLOW_MACHINE=nuc
if cd "$repo"; then
	echo built >built.txt
	git add built.txt
	git -c core.hooksPath=/dev/null commit -qm 'Build it'
	mem log "walked $slug at $(git rev-parse HEAD)" >/dev/null
	before=$ran
	run_pages parallel
	[ "$((ran - before))" -ge 4 ] && ok "parallel.md gave its lines" ||
		notok "parallel.md gave its lines" "only $((ran - before)) ran"
	is "$(git -C "$main" ls-remote origin 'refs/heads/claim/workflow-m1-a')" "" "its claim is gone from origin"
	is "$(git -C "$main" ls-remote origin 'refs/heads/turn/*')" "" "and so is its turn"
fi
unset MEM_MILESTONE MEM_PROJECT
cd "$main" || exit 1

# --- a group of milestones -----------------------------------------------------
{
	printf '# roadmap: scratch\n\n- [ ] w1-a One\n- [ ] w1-b Two\n- [ ] w2-a Three  [after: w1-a]\n- [ ] w3-a Four\n' |
		mem roadmap --stdin
	mem roadmap --status approved
	printf '# plan: w1-b\n\n### 1. A word\n- [ ] It says To ship\nAfter: none\n' | mem plan w1-b --stdin
	git fetch -q origin
	workflow go workflow --wide
} >"$T_TMP/wide.log" 2>&1 || notok "go starts the group" "$(cat "$T_TMP/wide.log")"
is "$(claimed | grep workflow-w | paste -sd' ')" '"claim/workflow-w1-a" "claim/workflow-w1-b" "claim/workflow-w2-a" "claim/workflow-w3-a"' \
	"the group is claimed"
repo=$HOME/.cache/workflow-w1-a/tree
export MEM_PROJECT=workflow AMX_ID=workflow-w1-a
if cd "$repo"; then
	wide=1 trunk=cloud/workflow-w1-a name=agent-2 from=$(git rev-parse HEAD)
	before=$ran
	mem log 'dispatched w1-b on worktree-agent-2' >/dev/null
	run_pages wide
	[ "$((ran - before))" -ge 20 ] && ok "wide.md gave its lines" || notok "wide.md gave its lines" "only $((ran - before)) ran"
	like "$OUT" '^landed: w1-b of workflow' "the group lands what is merged"
	like "$OUT" '^land: parked, so still open: w1-a' "and keeps the parked one open"
	is "$(claimed | grep workflow-w1)" '"claim/workflow-w1-a"' "which stays claimed"
	like "$(cd "$main" && mem roadmap)" '^- \[ \] w3-a Four  \[solo\]' "the risky one is marked to run alone"
fi
unset MEM_PROJECT
wide=
cd "$main" || exit 1

# The wait for a held turn ends by itself when its holder stops answering: one
# that went on for every exit 3 never woke the run that has to ask Saiful.
# Here workflow says one line of a list each time it is asked.
loop=$(grep -E '^ +(until|while) .*workflow turn take' "$WF_ROOT/skills/orchestrate/parallel.md")
mkdir -p "$T_TMP/turns"
write_exec "$T_TMP/turns/workflow" <<'EOF'
#!/bin/sh
list=${0%/*}/list
read -r code line <"$list" || { echo 'asked once too often'; exit 3; }
sed -i 1d "$list"
echo "$line"
exit "$code"
EOF
write_exec "$T_TMP/turns/sleep" <<'EOF'
#!/bin/sh
exit 0
EOF
waited() { # waited <code and line>... -- the last line the loop printed
	printf '%s\n' "$@" >"$T_TMP/turns/list"
	PATH=$T_TMP/turns:$PATH timeout 5 bash -c "$loop" | tail -1
}
held='3 turn: held by mini shop-m1-b'
is "$(waited "$held" "$held" '0 turn: yours')" "turn: yours" "the wait ends once the turn is free"
is "$(waited "$held" "$held; mini is offline")" "turn: held by mini shop-m1-b; mini is offline" \
	"and once its holder's machine is offline"
is "$(waited "$held" "$held; the hub cannot say whether it runs")" \
	"turn: held by mini shop-m1-b; the hub cannot say whether it runs" "and once the hub cannot say"
is "$(waited "$held" '1 ')" "" "and on an origin that does not answer"

# A thread's own wait fits in one Bash call, so it is run again.
loop=$(grep -E '^ +for .*workflow turn take' "$WF_ROOT/skills/orchestrate/cloud.md")
is "$(waited "$held" "$held" '0 turn: yours')" "turn: yours" "a thread's wait ends once the turn is free"
is "$(waited "$held" '1 ')" "" "and a thread's on an origin that does not answer"
is "$(waited "$held" "$held" "$held" "$held")" "turn: held by mini shop-m1-b" "and after four looks"

# The wording the checks-next review stopped: nothing made walk.log before
# the watch began, so it ended at once and stopped a healthy walk.
cat >"$d/old.md" <<'EOF'
Brief the walker to append one line per step to
`~/.cache/<project>-<milestone>-old/walk.log`. Start `workflow watch --quiet 10m`
on it, with `run_in_background: true`.
EOF
IFS=$'\t' read -r _ line rest < <(lines "$d/old.md")
said=$(run_line watch "$line" "$rest")
like "$said" '^not ok .*workflow watch' "a watch on a file nothing made is caught"

# A command no skill, agent, hook or prompt gives a line for is one nobody
# runs, as `workflow release` was. These are Saiful's own, and lint-msg
# is in the prompt `workflow go` writes for a repo whose hook runs its suite.
saifuls=' install pause unpause route lint-msg '
for command in $(workflow help | sed -n 's/^  \([a-z][a-z-]*\).*/\1/p' | sort -u); do
	[[ $saifuls == *" $command "* ]] && continue
	if grep -rqE "workflow $command([ \`\"]|\$)" "$WF_ROOT"/{skills,agents,hooks,cloud} \
		"$WF_ROOT/workflow/src/cloud-prompt.txt"; then
		ok "some page runs workflow $command"
	else
		notok "some page runs workflow $command" "no skill, agent, hook or prompt names it"
	fi
done

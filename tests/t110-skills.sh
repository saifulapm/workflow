#!/usr/bin/env bash
# Every skill and agent the workflow ships keeps its description under 200
# characters. A harness carries each description on every turn, and a long
# one tends to restate the body's steps, which an agent then follows instead
# of the body.
source "$(dirname -- "$0")/lib.sh"
t_init

for file in "$WF_ROOT"/skills/*/SKILL.md "$WF_ROOT"/agents/*.md; do
	name=${file#"$WF_ROOT"/}
	description=$(sed -n 's/^description: //p' "$file" | head -1)
	isnt "${#description}" 0 "$name: has a description"
	if [ "${#description}" -lt 200 ]; then length=short; else length="${#description} characters"; fi
	is "$length" short "$name: its description is under 200 characters"
done

# After a compaction, Claude Code attaches each skill again cut at 20,000
# characters, so a rule past that point is lost for the rest of the session.
for file in "$WF_ROOT"/skills/*/SKILL.md; do
	size=$(wc -c < "$file")
	if [ "$size" -lt 20000 ]; then fits=yes; else fits="$size bytes"; fi
	is "$fits" yes "${file#"$WF_ROOT"/}: under 20,000 bytes"
done

# A cloud session reads its rules from the file the cloud prompt names, so
# that file ships in the orchestrate skill's folder.
named=$(grep -o 'the [^ ]* file in its folder' "$WF_ROOT/workflow/src/cloud-prompt.txt" | cut -d' ' -f2)
isnt "$named" "" "cloud prompt: names the orchestrate file it follows"
if [ -f "$WF_ROOT/skills/orchestrate/$named" ]; then shipped=yes; else shipped=missing; fi
is "$shipped" yes "cloud prompt: skills/orchestrate/$named ships"

# A question only Saiful may answer says so, so a route that lets another
# answerer take a person's questions never takes these.
skill() { cat "$WF_ROOT/skills/$1/SKILL.md"; }
like "$(skill plan | grep 'Review the <name> roadmap')" 'mem ask --for saiful' \
	"plan: the roadmap review is Saiful's"
like "$(skill grill | grep 'mem ask')" 'mem ask --for saiful' "grill: its questions are Saiful's"
# A fixed summary slug overwrote the 2026-10-15 grill's summary on 2026-11-18.
like "$(skill grill | sed -n '/^## 6\./,/^## 7\./p')" 'grilling-summary-<topic>' \
	"grill: each grill's summary page is named after its topic"
like "$(skill grill | sed -n '/^## 7\./,$p')" 'spec-<topic>' \
	"grill: a later grill's spec is named after its topic"
like "$(skill grill | sed -n '/^## 1\./,/^## 2\./p')" 'research-summary-<topic>' \
	"grill: a later grill's research summary is named after its topic"
like "$(skill plan | sed -n '/^## 1\./,/^## 2\./p')" 'spec-<topic>' \
	"plan: it reads the spec page the grill named"
like "$(skill orchestrate | sed -n '/^Saiful.s, asked without waiting/,/^These are/p')" \
	'mem ask --for saiful' "orchestrate: push, spend, secrets and taste are Saiful's"

# Agents guessed these mem commands 100 times in two weeks
# (audit-mem-2026-11-05); the mem skill names the command to use for each.
for guess in 'mem finding show' 'mem plan show' 'mem list' 'mem show handoff' \
	'mem handoff --show' 'mem questions --all'; do
	like "$(skill mem | grep -F "| \`$guess")" '| `mem ' "mem: names the command for $guess"
done

# 607 ideas were written in two weeks and about 26 read: planning reads them.
like "$(skill plan | sed -n '/^## 1. Read/,/^## 2/p')" 'mem search --kind idea' \
	"plan: the Read step lists the project's ideas"

# A Claude Project's milestone runs in the cloud from start to landing: a
# task for Saiful's hands is a question with done and hold, never a park for
# a device. A device still takes up an old local-only handoff from the
# reviewed, walked work it names.
rules=$(skill plan | sed -n '/^## 4/,/^## 5/p')
like "$rules" 'Runs on:' "plan: a Claude Project's plan says where it runs"
like "$rules" 'options are `done` and `hold`' "plan: a task for his hands is a question"
like "$(cat "$WF_ROOT/skills/orchestrate/cloud.md")" 'Never park for a device' \
	"orchestrate cloud: it never parks for a device"
like "$(skill orchestrate | sed -n '/half done/,/^$/p')" 'review and walk done at' \
	"orchestrate: a device leg starts from the reviewed, walked work"

# A parallel project's orchestrator builds, pushes and lands on its own
# milestone's branch; taking main for the trunk would commit beside the others.
like "$(skill orchestrate | tr '\n' ' ')" '`MEM_MILESTONE` set \(a parallel project\), `parallel\.md`; on a goal of several milestones, both it and `wide\.md`' \
	"orchestrate: a milestone's session reads parallel.md, and a group's wide.md too"
parallel=$(tr -s ' \n' ' ' <"$WF_ROOT/skills/orchestrate/parallel.md")
like "$parallel" 'Start the walker after `turn verify` returns' "parallel: a walk waits for the verify"
like "$parallel" 'on `cloud/<project>-<milestone>`\. That branch is the trunk' \
	"orchestrate parallel: the trunk is the milestone's branch"
like "$parallel" 'After each task lands on the trunk, and after each fix: git push origin cloud/<project>-<milestone>' \
	"orchestrate parallel: each landed task is pushed"
# Two milestones on one staging walk each other's code, and two new migrations
# take one number, unless each step runs inside the turn, in this order.
like "$parallel" 'Inside the turn, in this order: 1\. Rebase on .* 2\. Renumber your new database migrations.* next free number.* 3\. .*workflow turn verify 4\. Deploy staging.* 5\. Walk .* 6\. Land' \
	"orchestrate parallel: rebase, renumber, verify, deploy staging, walk and land, all inside the turn"

# A plan's acceptance line that already held on the base built nothing, twice
# (workflow m2b-clean-commits and m3-ask-not-park): rule 10 drops such a line.
like "$(skill plan | sed -n '/^10\. /,/^Store each plan/p')" 'already passes on the base names nothing' \
	"plan: rule 10 drops an acceptance line the base already passes"

# One orchestrator given several milestones would hold them all up on one that
# waits for him.
like "$(skill plan | sed -n '/^## 3\./,/^## 4/p' | tr '\n' ' ' | tr -s ' ')" \
	'takes real payments, changes live data or needs a production deploy with `\[solo\]`' \
	"plan: a milestone that waits for him on the way runs alone"

# A plan promised a number counted in the code, not on production, three
# times (lareys-trendsi m7, m15 and m21): rule 11 has each number name where
# it was counted.
like "$(skill plan | sed -n '/^11\. /,/^Store each plan/p')" 'names where it was counted' \
	"plan: rule 11 has each number a plan promises name where it was counted"

# A plan's Decisions named values the API does not take, twice (ebdfy-admin
# m57's refund reason Goodwill, animations m10): rule 5 reads each in the
# API's schema or source before the plan is stored.
five=$(skill plan | sed -n '/^5\. /,/^6\. /p' | tr '\n' ' ' | tr -s ' ')
like "$five" "each value a Decisions line names" "plan: rule 5 reads each Decisions value"
like "$five" "the API's schema or source" "plan: in the API's schema or source"

# claude.ai runs none of the kit's hooks in a Project's thread (#00WSF3X3), so
# a thread that looked for them lost a minute and filed a finding each time.
unlike "$(cat "$WF_ROOT/skills/orchestrate/cloud.md")" 'hooks ran|hooks-in-threads' \
	"orchestrate cloud: a thread looks for no hooks"

# With no hooks no guard refuses a shell line there, so a thread and its
# subagents get three of the guard's rules in words, and only three: more
# would thin out the attention each gets (#BN0BYMD1).
rules=$(sed -n '/^- No guard refuses/,/^- /p' "$WF_ROOT/skills/orchestrate/cloud.md" | sed '$d')
said=$(tr '\n' ' ' <<<"$rules" | tr -s ' ')
is "$(grep -cE '^  [0-9]+\. ' <<<"$rules")" 3 "orchestrate cloud: three shell rules, no more"
like "$said" 'none of the kit.s hooks' "orchestrate cloud: it says why no guard refuses"
like "$said" '1\. A commit is a Bash call of its own, made after you read the test.s result' "orchestrate cloud: a commit is its own call"
like "$said" '2\. .*to a file.*never .*`head` or `tail`' "orchestrate cloud: test output goes to a file"
like "$said" '3\. .*`pgrep -f` or `pkill -f`' "orchestrate cloud: no pgrep -f, no pkill -f"
like "$said" "every subagent's brief" "orchestrate cloud: the rules go in each subagent's brief"

# A thread's subagent started from main, without the tasks landed on the
# milestone branch, and its worktree has none of the hook's installs: the
# thread proves the first one, or builds alone (#RF8XKAV0).
prove=$(sed -n '/^- Prove a subagent/,/^- /p' "$WF_ROOT/skills/orchestrate/cloud.md" | sed '$d' | tr '\n' ' ' | tr -s ' ')
like "$prove" 'before the first dispatch' "orchestrate cloud: the first worktree is proven before a dispatch"
like "$prove" 'once a task of yours has landed.*the same commit' \
	"orchestrate cloud: and once the branch is ahead of main, since before that any base looks right"
like "$prove" 'git rev-parse HEAD.*cloud/<project>-<milestone>' "orchestrate cloud: its commit is the milestone branch's"
like "$prove" 'the test fails there.*build every task solo' "orchestrate cloud: and a targeted test passes there"
like "$prove" 'isolation is refused.*build every task solo' "orchestrate cloud: or every task is built solo"

# ebdfy-ui m27's thread sat 82 minutes on a step the safety check blocked,
# with no handoff: it asks naming the command, and parks before its turn ends.
blocked=$(sed -n '/safety check blocks a step/,/^- /p' "$WF_ROOT/skills/orchestrate/cloud.md")
like "$blocked" 'naming the exact command' "orchestrate cloud: a blocked step is asked naming its command"
like "$blocked" 'parked: blocked: <step> [(]#<id>[)]' "orchestrate cloud: a turn that ends on a blocked step parks first"

# His hub types his answer into the thread, since the safety check never
# reads what wait-answer prints (g2-answer-typed): the thread takes it as his.
relayed=$(sed -n '/starts `Saiful answered your question`/,/^- /p' "$WF_ROOT/skills/orchestrate/cloud.md")
like "$relayed" 'is his word' "orchestrate cloud: an answer his hub typed is his word"
like "$relayed" 'as on a line he typed' "orchestrate cloud: it is acted on as a line he typed"
like "$relayed" 'once, not once for each' "orchestrate cloud: the step an answer clears runs once"

# A thread asks before each of the six destructive kinds (#NHEQRXY1), files a
# held line with its exact text and sends it again with the yes, and starts a
# local agent only for what the cloud cannot do (m4-device-tmux).
cloud=$(cat "$WF_ROOT/skills/orchestrate/cloud.md")
for kind in 'a delete or an overwrite of something that exists' 'making something public' \
	"a change to a token or to a person's" 'anything that costs money' \
	'a forced push or a moved' 'a command whose effect you cannot state'; do
	like "$cloud" "$kind" "orchestrate cloud: asks before $kind"
done
like "$(sed -n '/^- Before any of these six/,/^- /p' "$WF_ROOT/skills/orchestrate/cloud.md")" \
	'mem ask --for saiful' "orchestrate cloud: the six kinds are asked with mem ask"
six=$(sed -n '/^- Before any of these six/,/^- /p' "$WF_ROOT/skills/orchestrate/cloud.md")
like "$six" 'a production deploy asks each time' "orchestrate cloud: a live project's production deploy asks each time"
like "$six" 'stage is development' "orchestrate cloud: a project in development deploys a Worker after its walk"
like "$six" 'with no `mem ask`' "orchestrate cloud: a development Worker deploy asks nothing"
like "$six" 'mem tell "<worker> <version> live, roll back to <version>"' \
	"orchestrate cloud: a development deploy tells Slack its version and the way back"
like "$six" 'npm and CDN releases and Shopify app deploys' "orchestrate cloud: the stage leaves npm, CDN and Shopify releases alone"
held=$(sed -n '/prints `ask: <line>`/,/^- /p' "$WF_ROOT/skills/orchestrate/cloud.md")
like "$held" 'exact line' "orchestrate cloud: a held line is asked with its exact text"
like "$held" 'device tmux send --yes <id>' "orchestrate cloud: a yes sends the held line again"
like "$held" 'tried once more, then' "orchestrate cloud: another failure is tried once, then asked"
like "$held" 'Only a yes he gives on the' "orchestrate cloud: a yes typed in the thread does not release a held line"
like "$held" 'asked: #<id>' "orchestrate cloud: the device asks a held line's question and names it"
unlike "$held" 'mem ask' "orchestrate cloud: a thread never asks a held line's question itself"
wall=$(sed -n '/^- The tmux session runs behind a wall/,/^- /p' "$WF_ROOT/skills/orchestrate/cloud.md")
like "$wall" 'send it again with `device tmux send --no-wall' "orchestrate cloud: a line the wall cannot serve is asked with --no-wall"
like "$wall" 'Never work around the wall' "orchestrate cloud: never work around the wall"
like "$wall" 'the wall cannot start on <machine>' "orchestrate cloud: a wall that cannot start is a question"
# One yes to a release line covers its next three pushes (r5-release-yes).
release=$(sed -n '/^- A release, a line that pushes a tag/,/^- /p' "$WF_ROOT/skills/orchestrate/cloud.md")
like "$release" 'refs/tags/<tag>' "orchestrate cloud: a release line names its tag as refs/tags/<tag>"
# A thread's own safety check refused `git push -f` of a tag twice, even
# after Saiful's yes (r5 walk, #0QGD8RGC); m38's delete-then-push lines ran.
like "$release" 'git push origin :refs/tags/<tag>; git push origin refs/tags/<tag>' \
	"orchestrate cloud: a release line moves its tag by delete then push"
unlike "$release" 'push -f' "orchestrate cloud: a release line forces no push"
like "$release" 'no sha in it' "orchestrate cloud: a release line names no sha, so the same line pushes again"
like "$release" '3 more times within 24 hours of his yes' "orchestrate cloud: a release yes covers three re-pushes in a day"
like "$release" 'device tmux end' "orchestrate cloud: a fix reaches the device by ending the job"
like "$release" 're-push <n> of 3 of <tag>' "orchestrate cloud: each re-push shows in Slack"
like "$release" 'without `--yes`' "orchestrate cloud: a release line the yes no longer covers is asked again"
# The safety check refused delete-then-push too, even after a hub and a Slack
# yes; only Saiful's words typed in the thread passed it (r5 walk 3, #XZ9KCMQR).
like "$release" 'type his yes into this thread' "orchestrate cloud: a refused release line asks for his typed yes"
like "$release" 'parked: blocked: <step> [(]#<id>[)]' "orchestrate cloud: a refused release line parks blocked"
like "$(sed -n '/prints `ask: <line>`/,/^- /p' "$WF_ROOT/skills/orchestrate/cloud.md")" 'a release line, below' \
	"orchestrate cloud: the held line's once points at the release yes"
like "$cloud" 'never for builds, tests or' "orchestrate cloud: a local agent is never for builds, tests or code"
like "$cloud" 'a phone on adb, or iOS on the Mac' "orchestrate cloud: a local agent only for the screen, adb or iOS"

# device run is gone (m5-device-deploy): the device's programs and an app's
# staging deploy go through device tmux, in the deploy worktree, and a
# locked pass is asked of Saiful.
dogfood=$(skill dogfood)
for page in "$dogfood" "$cloud" "$(skill plan)"; do
	unlike "$page" '`device run[` ]' "skills: no page names device run"
done
for tool in adb podman gh cf; do
	like "$(sed -n '/^- Terminal work on the device/,/^- /p' "$WF_ROOT/skills/orchestrate/cloud.md")" "$tool" \
		"orchestrate cloud: $tool goes through device tmux"
	like "$dogfood" "$tool" "dogfood: $tool goes through device tmux"
done
like "$dogfood" "device tmux send 'workflow shopify deploy <app>'" \
	"dogfood: an app's staging deploy is typed into device tmux"
like "$dogfood" 'device browser goto <url>' "dogfood: the walk opens the walk line's url"
like "$dogfood" 'end with `playwright-cli -s=<name> detach`' "dogfood: a walk in his Chromium ends by detaching"
like "$cloud" "device tmux send 'workflow shopify deploy <app>'" \
	"orchestrate cloud: an app's staging deploy is typed into device tmux"
like "$cloud" '~/.cache/workflow-cloud/<repo>' "orchestrate cloud: tmux works in the deploy worktree"
like "$cloud" 'device with-secrets <project> -- <command>' "orchestrate cloud: a theme's secrets come through with-secrets"
like "$(sed -n '/pass is locked on/,/^- /p' "$WF_ROOT/skills/orchestrate/cloud.md")" 'unlock' \
	"orchestrate cloud: a locked pass is asked of Saiful"
like "$cloud" 'after a later push run `device' "orchestrate cloud: a later push starts a new tmux session"
# r3-walk-line: land refuses code its walk did not see with `land: refused:`,
# which a thread clears itself, never by asking Saiful.
prompt=$(tr '\n' ' ' < "$WF_ROOT/workflow/src/cloud-prompt.txt")
refusal=$(sed -n '/^  - A line starting `land: refused:`/,/^  - /p' "$WF_ROOT/skills/orchestrate/cloud.md" | tr '\n' ' ' | tr -s ' ')
for text in prompt refusal; do
	like "${!text}" 'land: refused:' "$text: names land's refusal"
	like "${!text}" 'walked <milestone> at <sha>' "$text: a refusal is cleared by a re-walk's line"
	like "${!text}" 'tests-only after <sha>: <why>' "$text: or by the tests-only line"
	like "${!text}" 'never a question for Saiful' "$text: a refusal is never asked"
done
# r3-walk-line: land reads the walk line, so a passing walk ends with it.
like "$(sed -n '/^## 6\./,$p' <<<"$dogfood")" 'mem log "walked <milestone> at <sha>"' \
	"dogfood: a passing walk ends with its walk line"
six=$(skill orchestrate | sed -n '/^## 6/,/^## 7/p')
like "$six" 'no walk: <why>' "orchestrate: a milestone with nothing to open logs no walk"
like "$six" 'walked <milestone> at <sha>' "orchestrate: a walk it runs itself ends with the walk line"
like "$six" 'workflow watch --quiet 10m' "orchestrate: a walker runs under a 10-minute watch"
like "$(skill orchestrate | sed -n '/^## 5/,/^## 6/p')" 'workflow watch --quiet 10m' \
	"orchestrate: a reviewer runs under a 10-minute watch"
# checks-next review: the walk log does not exist at launch, the walker
# makes its scratch folder itself, and a watch outlives an agent that
# returned, so each read as a hang.
sixj=$(tr '\n' ' ' <<<"$six" | tr -s ' ')
like "$sixj" 'Make `~/.cache/<project>-<milestone>/`' "orchestrate: the walk folder is made before its watch"
like "$sixj" 'keep its screenshots there' "orchestrate: the walker's screenshots land in the watched folder"
like "$sixj" 'If it exits while the walker runs' "orchestrate: a watch's exit stops only a walker still running"
like "$sixj" 'once the walker returns, stop the watch' "orchestrate: a returned walker's watch is stopped"
like "$sixj" 'When a walker returned or was stopped, append `walk ended` to its `walk.log`' \
	"orchestrate: a walk that is over says so in its log, and holds no suite back"
fivej=$(skill orchestrate | sed -n '/^## 5/,/^## 6/p' | tr '\n' ' ' | tr -s ' ')
like "$fivej" 'exits while the reviewer runs' "orchestrate: a watch's exit stops only a reviewer still running"
like "$fivej" 'once it returns, stop the watch' "orchestrate: a returned reviewer's watch is stopped"
# r3-walk-line: a flake is logged, never slept or retried away, and blocks
# the review until a commit fixes its cause or deletes the test.
three=$(skill orchestrate | sed -n '/^## 3\./,/^## 4\./p' | tr '\n' ' ' | tr -s ' ')
like "$three" 'mem log "flake: <test file> failed then passed at <sha>"' "orchestrate: a flake is logged"
like "$three" 'never a sleep or a retry until green' "orchestrate: a flake gets no sleep or retry"
reviewer=$(tr '\n' ' ' < "$WF_ROOT/agents/reviewer.md" | tr -s ' ')
like "$reviewer" "grep -F 'flake: '" "reviewer: it reads the milestone's flake lines"
like "$reviewer" 'is a `\[blocks\]` finding naming its test file' "reviewer: a flake is a block"
like "$reviewer" 'deletes the test and says why' "reviewer: a flake clears by a fix or a reasoned delete"
# r3-walk-line: a bare `cd <worktree> &&` at the top of a command is
# refused by the cd guard; orchestrate writes git -C or a (cd ...) subshell.
unlike "$(skill orchestrate)" '(^|[^(])cd +("?\$w|"?\$\{w\}|<worktree>|[^ ]*worktrees/)' \
	"orchestrate: no bare cd into an agent worktree"
like "$(skill orchestrate | sed -n '/^\*\*Land each result yourself/,/^## 3/p')" '[(]cd "[$]w" && <targeted test>[)]' \
	"orchestrate: it reruns a subagent's test in a subshell"
mem=$(skill mem | tr '\n' ' ' | tr -s ' ')
like "$mem" 'Global is only for a rule that holds in every project' "mem: global is for every project's rules"
like "$mem" 'goes in that project, even when you work in another' "mem: a product's rule goes in its project"
# u1-skeleton's guard brief named seven mem subcommands to refuse, and the
# review found four more passing: a guard's brief starts from every command.
like "$(skill orchestrate | sed -n '/^\*\*Delegate/,/^\*\*Stalls/p' | tr '\n' ' ' | tr -s ' ')" \
	'starts from every command of that family and names the exceptions' \
	"orchestrate: a guard's brief is an allowlist"
# k1-checks-next: each workflow Check an orchestrator writes reaches
# checks-next, and a checks milestone releases itself before its refill.
land=$(skill orchestrate | sed -n '/^## 7\./,/^## 8\./p' | tr '\n' ' ' | tr -s ' ')
like "$land" 'run `workflow check add "<its heading>"`' \
	"orchestrate: a workflow Check goes to checks-next"
like "$land" 'run the `run:` line it printed after your own step 5, never in its place' \
	"orchestrate: checks-next starts after the orchestrator's own next milestone"
like "$land" 'When it prints `full` or `skipped`, the Check waits on the lessons page' \
	"orchestrate: a full checks-next, or an open milestone's Check, stays on the lessons page"
like "$land" 'run `workflow release --milestone <slug>`' \
	"orchestrate: a checks milestone releases itself"
like "$land" 'then after the tick run `workflow check refill`' \
	"orchestrate: a landed checks-next refills after its release"
like "$(skill orchestrate | tr '\n' ' ' | tr -s ' ')" 'Never push, but for `workflow release` of a checks milestone' \
	"orchestrate: the one push without asking is the checks release"

# A section of a file with its line breaks folded to spaces, so a pinned
# sentence matches however the file wraps it.
section() { sed -n "/$2/,/$3/p" "$WF_ROOT/$1" | tr -s ' \n' ' '; }

# palmshop m52's 6-hour stop counted the hours it sat parked on a question.
park=$(section skills/orchestrate/SKILL.md '^## 8\.' '^## Hygiene')
like "$park" 'The 6-hour stop counts active time: the sum of the spans from each start or resume to the next park' \
	"orchestrate: the 6-hour stop counts active time"
like "$park" 'Each parked handoff ends with `active: <n> min`' "orchestrate: a parked handoff states its active minutes"
like "$park" 'so a run parked twice leaves both waits out' "orchestrate: every wait is left out"
like "$park" 'Started 05:32, parked 07:02 [(]`active: 90 min`[)], resumed 11:09: at 11:19 the active time is 100 min, so no stop\.' \
	"orchestrate: the active-time example"
like "$park" 'write a handoff starting `parked: 6-hour stop, <where you stopped>`, then `amx stop --force "[$]AMX_ID"`' \
	"orchestrate: the stop itself is unchanged"

# palmshop m52 asked Saiful before each staging deploy, though the cloud page
# and his standing yes both allowed it.
asks=$(section skills/orchestrate/SKILL.md '^## 4\.' '^## 5\.')
like "$asks" 'A staging deploy runs without asking; a production deploy asks each time\.' \
	"orchestrate: a staging deploy asks nothing"
like "$asks" "An answer of Saiful's that gives a standing yes for a step in this project covers that step: cite the answer's id and do not ask again\." \
	"orchestrate: a standing yes covers its step, cited by id"
like "$asks" 'A standing yes never covers a production deploy, and a push or a tag asks each time' \
	"orchestrate: a standing yes covers no production deploy, push or tag"

# A flake in a file the milestone never touched blocked palmshop m52's review,
# though nothing the milestone did could have caused it.
flakes=$(section agents/reviewer.md '^4\. Read the milestone.s flake lines' '^A finding names')
like "$flakes" 'Each line whose sha is in the range and whose test file the range touches is a `\[blocks\]` finding naming its test file' \
	"reviewer: a flake in a touched file blocks"
like "$flakes" 'A line in the range whose test file the range never touched is a `\[later\]` finding, not a block' \
	"reviewer: a flake in the range in an untouched file is a later finding"
# Every review of three landed milestones read past a Back that skipped a
# screen, a comment that widened the page, and a dead header heart the range
# relied on in a file it never changed.
unseen=$(section agents/reviewer.md '^3\. Read the diff' '^4\. Read the milestone')
like "$unseen" 'a tap or a Back the milestone relies on that lands nowhere or on the wrong screen, also through a file the range never changed' \
	"reviewer: it follows each tap and Back, into unchanged files too"
like "$unseen" 'typed text with no rule to wrap or clip one long word' "reviewer: it looks for the rule that wraps one long word"
# Planned code that is bigger than it needs to be passed every review: the
# reviewer looked only for code the plan did not ask for.
simpler=$(section agents/reviewer.md '^5\. Ask whether' '^A finding names')
like "$simpler" 'could be simpler' "reviewer: it asks whether the landed code could be simpler"
like "$simpler" 'at most one' "reviewer: it names at most one simplification"
like "$simpler" 'always `\[later\]`' "reviewer: a simplification never blocks"
cadence=$(section skills/orchestrate/SKILL.md '^- \*\*Flakes' '^- \*\*Never in a hook')
like "$cadence" "A flake in a file the milestone's diff touched blocks the review until a commit fixes its cause, or deletes the test and says why" \
	"orchestrate: a flake in a touched file blocks"
like "$cadence" 'One in a file the diff never touched is a finding: file it with `mem finding add' \
	"orchestrate: a flake in an untouched file is filed as a finding"
start=$(section skills/orchestrate/SKILL.md '^## 0\.' '^## 1\.')
like "$start" "Read the project's flake lines, .mem log --limit 1000 [|] grep -F 'flake: '.: a test file with lines in two milestones and no fix since is your first task: fix its cause, or delete it with the reason written\." \
	"orchestrate: a file that flaked in two milestones is the first task"

# A mock written from memory passed while the real API answered otherwise,
# and a test of a two-guard behaviour stayed green with either guard gone.
red=$(section skills/tdd/SKILL.md '^## 2\. Red' '^## 3\. Green')
like "$red" 'A mock at a boundary takes its behaviour from a source outside the test: a recorded response, the dependency.s docs or types, or a contract test\.' \
	"tdd: a mock takes its behaviour from outside the test"
like "$red" 'mock drift' "tdd: it names mock drift"
green=$(section skills/tdd/SKILL.md '^## 3\. Green' '^## 4\. Commit')
like "$green" 'When a behaviour rests on more than one guard, break each guard alone: the test fails each time\.' \
	"tdd: each guard alone is proved"
review=$(section skills/orchestrate/SKILL.md '^## 5\.' '^## 6\.')
like "$review" "Before the review, run every check the plan's own sections name, not only the tasks' checks" \
	"orchestrate: the plan's own checks run before the review"

# A count carried past a 6-hour stop would stop the next session at once,
# and a session that carried on after a park would never resume.
park=$(section skills/orchestrate/SKILL.md '^## 8\.' '^## Hygiene')
like "$park" 'the sum so far, and a resumed session adds its own span to it' \
	"orchestrate: a resumed session adds its span to the handoff's sum"
like "$park" 'Carrying on after a park is a resume, and a session started after a 6-hour stop counts from 0\.' \
	"orchestrate: the count starts again after a 6-hour stop"
like "$(section skills/orchestrate/SKILL.md '^- \*\*Flakes' '^- \*\*Never in a hook')" \
	'file it with `mem finding add --milestone <slug> --step flake`' \
	"orchestrate: an untouched file's flake is filed with the flags mem requires"

# palmshop m52 threw away green 25-minute gates over one file that failed
# under load and passed alone (#JRM9B14Y).
cadence=$(section skills/orchestrate/SKILL.md '^## 3\.' '^## 4\.')
like "$cadence" 'On a red gate, rerun each failed file alone: the wave is green when the verify exits 0, or when every failed file passes alone\.' \
	"orchestrate: a red gate reruns its failed files alone"
hygiene=$(section skills/orchestrate/SKILL.md '^## Hygiene' '^## zzz')
like "$hygiene" "before a suite-hook repo's \`--no-verify\`\. Skip it nowhere else\." \
	"orchestrate: --no-verify only in a suite-hook repo"
# ebdfy-admin m57: Saiful's answer #3FYM1EM0 asked for a median of 10 moves,
# no task built it, and the test still timed one move. The start lists such
# answers and the plan's Decisions lines, and each is some task's acceptance.
start=$(section skills/orchestrate/SKILL.md '^## 0\.' '^## 1\.')
like "$start" 'List each Decisions line of the plan that says what the product does' \
	"orchestrate: the start lists the plan's Decisions lines"
like "$start" 'each answered question of the project whose change no `mem log` line names as built' \
	"orchestrate: the start lists the answers no log line names as built"
like "$start" '#3FYM1EM0 said "median of 10 moves", and the test still timed one move\.' \
	"orchestrate: the unbuilt answer's example is the lesson's"
cut=$(section skills/orchestrate/SKILL.md '^## 1\.' '^## 2\.')
like "$cut" 'Each line of that §0 list is an acceptance line of some task; a line no task holds is a new task\.' \
	"orchestrate: each listed line is some task's acceptance, or a new task"
review=$(section skills/orchestrate/SKILL.md '^## 5\.' '^## 6\.')
like "$review" 'review focus and Decisions lines, word for word' \
	"orchestrate: the reviewer's brief holds the Decisions lines"
# ebdfy-admin m58 and m61: live tests pinned strings a wave changed, and the
# live suite found them 80 minutes after the tasks landed.
cadence=$(section skills/orchestrate/SKILL.md '^## 3\.' '^## 4\.')
like "$cadence" 'After a batch of merges, first run each test file `workflow touched-tests --since <the sha before the wave>` prints, then the full suite once in the background' \
	"orchestrate: a wave runs the files touched-tests prints, then the full suite"
# lathe m56: a cleanup removed walk folders the verify page cites, and 24
# screenshots were walked again; the guard refuses it, and the walker is told.
clean=$(section skills/dogfood/SKILL.md '^## 6\.' '^Then report')
like "$clean" 'never a glob, and never a folder the verify page names: its screenshots are cited' \
	"dogfood: a walker keeps a folder the verify page names"
# workflow c1-gates: a lessons page written from a 50-minute-old copy
# dropped another machine's lesson; the write passes the base its read printed.
keep=$(section skills/orchestrate/SKILL.md '^## 7\.' '^## 8\.')
like "$keep" 'mem wiki lessons > "\$d/l.md" # prints its base' \
	"orchestrate: the lessons read prints its base"
like "$keep" 'mem wiki lessons --stdin --base <base> --note' \
	"orchestrate: the lessons write passes that base"

# A session with several milestones builds them side by side. Each rule here
# holds one way that goes wrong: two migrations with one number, a milestone
# merged before its review, a stuck one that stops the rest, a fix that breaks
# a page another milestone's walk had passed.
wide() { section skills/orchestrate/wide.md "$1" "$2"; }
start=$(wide '^# orch' '^## 1\.')
like "$start" 'The hours are your goal.s, not SKILL\.md §8.s 6' "wide: a group stops at its goal's hours, not at 6"
like "$start" 'A fresh or summarised session reads it first and builds nothing twice' \
	"wide: the log is read before anything is built"
like "$start" '`built`, review it; `reviewed`, merge it; `merged`, check the group' \
	"wide: a milestone's newest line names its next step"
like "$start" '`landing`, land .* before anything else' "wide: a landing that died is finished first"
read_group=$(wide '^## 1\.' '^## 2\.')
like "$read_group" 'Give each new database migration its number now, .* in the order the milestones will merge' \
	"wide: each migration has its number before the builders start"
like "$read_group" 'Give each builder its own port\. A test account or a device goes to one builder at a time' \
	"wide: two builders share no port, account or device"
like "$read_group" 'needs a production deploy runs alone\. Put `\[solo\]` .* before anything of it is built' \
	"wide: a risky milestone leaves before it is built"
like "$read_group" 'build it alone on the trunk, before any builder starts' "wide: what two milestones need is built first"
like "$read_group" 'a line `t1`, `t2` and on for each acceptance line of its plan, all open' \
	"wide: each acceptance line starts open"
built=$(wide '^## 2\.' '^## 3\.')
like "$built" 'every milestone it waits on is merged' "wide: a waiting milestone starts from the other's commits"
like "$built" 'at most 3 at once for JS and 2 for Rust, in one message' "wide: the builders start together, within the caps"
like "$built" 'The whole suite is yours' "wide: a builder runs no whole suite"
# The guard refused a builder whose brief opened its commands any other way.
like "$built" '`VERIFY` alone on its line, .* the typecheck, the lint and the format' \
	"wide: a builder's brief passes the guard, with its lint"
reviewed=$(wide '^## 3\.' '^## 4\.')
like "$reviewed" 'Each milestone is reviewed alone, on its own branch' "wide: a milestone is reviewed before it is merged"
like "$reviewed" 'Fix each real `\[blocks\]` test-first on the milestone.s branch\. mem log "reviewed' \
	"wide: its blocks are fixed before the merge"
like "$reviewed" 'three `reviewer` subagents .* share its behaviours out among them' "wide: three reviewers share a milestone"
# palmshop's first group ran the fourth beside the three, and no line said how
# many of their blocks were real.
like "$reviewed" 'Once all three have returned, .* start a fourth on their findings' "wide: the checker waits for the findings"
like "$reviewed" 'mem log "reviewed <slug> at <sha>: <real> of <all> blocks real"' "wide: the review line counts the real blocks"
like "$reviewed" 'A mark is only a hint: .* a finding is dropped by you alone' "wide: a checker's mark drops no finding"
like "$reviewed" 'Merge one milestone at a time\. Read its whole diff yourself' "wide: each diff is read before its merge"
like "$reviewed" 'Run each test file it prints before the next merge' "wide: the touched tests run after each merge"
checked=$(wide '^## 4\.' '^## 5\.')
like "$checked" 'reads the whole range, .* for where the milestones meet' "wide: one review reads the group"
like "$checked" 'Above 16,000 added lines, split the range' "wide: a range past the measured size is split"
like "$checked" 'only when each opens a copy of the product of its own\. On a shared staging, one after another' \
	"wide: walkers share no staging"
like "$checked" 'No walker starts while the whole suite runs' "wide: no walk beside a whole suite"
like "$checked" 'After the last fix\*\*, run `workflow turn verify` once more' "wide: the suite is green after the last fix"
like "$checked" 'walk each step that opens a file it changed again' "wide: a fix walks the other milestones' steps again"
stuck=$(wide '^## 5\.' '^## 6\.')
like "$stuck" 'or a second failed attempt, stops it\. The others go on' "wide: a stuck milestone stops itself alone"
like "$stuck" 'Hand back each milestone that waits on it' "wide: what waits on a stuck one is given back"
like "$stuck" 'take it off the trunk' "wide: a milestone stuck after its merge leaves the trunk"
like "$(wide '^## 6\.' '$ NEVER')" 'its tasks, review and walk findings and minutes, .* then the group.s total' \
	"wide: the handoff counts each milestone and the group"
implementer=$(tr -s ' \n' ' ' <"$WF_ROOT/agents/implementer.md")
like "$implementer" 'Tick one only once its test was red, is green and is committed' \
	"implementer: an acceptance line is ticked beside its proof"
like "$implementer" 'Never merge, rebase onto the trunk, push' "implementer: it never merges or pushes"

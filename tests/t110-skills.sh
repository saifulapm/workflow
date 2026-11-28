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

# A plan's acceptance line that already held on the base built nothing, twice
# (workflow m2b-clean-commits and m3-ask-not-park): rule 10 drops such a line.
like "$(skill plan | sed -n '/^10\. /,/^Store each plan/p')" 'already passes on the base names nothing' \
	"plan: rule 10 drops an acceptance line the base already passes"

# A plan promised a number counted in the code, not on production, three
# times (lareys-trendsi m7, m15 and m21): rule 11 has each number name where
# it was counted.
like "$(skill plan | sed -n '/^11\. /,/^Store each plan/p')" 'names where it was counted' \
	"plan: rule 11 has each number a plan promises name where it was counted"

# Nothing showed whether a thread's hooks ran (retro-fixes, #R5JGX4HC): the
# kit's SessionStart writes `hooks ran: <session> in <project>`, and a
# thread's first step looks for its own line, filing a finding when it is
# missing, never a question.
first=$(awk '/^- /{n++} n==1' "$WF_ROOT/skills/orchestrate/cloud.md")
like "$first" 'mem log --project workflow' "orchestrate cloud: the first step reads workflow's log"
like "$first" '--limit 200 [|] grep -qF' "orchestrate cloud: it reads past the default 20 entries"
like "$first" "timeout 60 sh -c 'until mem log" "orchestrate cloud: it waits a minute for the line the hook writes in the background"
like "$first" 'hooks ran: [$]CLAUDE_CODE_REMOTE_SESSION_ID ' "orchestrate cloud: it looks for its own session's hooks line"
like "$first" 'mem finding add --project workflow --milestone hooks-in-threads --step 0 "hooks did not run in thread [$]CLAUDE_CODE_REMOTE_SESSION_ID"' \
	"orchestrate cloud: a missing line files a hooks-in-threads finding"
unlike "$first" 'mem ask' "orchestrate cloud: a missing hooks line asks nothing"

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

# One model never judges a look (spec-ui-pair): a thread that cannot start
# both designers parks with no look line, as a local run does.
pair=$(sed -n '/A look review needs both designers/,/^- /p' "$WF_ROOT/skills/orchestrate/cloud.md" | tr '\n' ' ' | tr -s ' ')
like "$pair" 'cannot start the Fable designer or the Opus designer' "orchestrate cloud: a look review needs both designers"
like "$pair" 'logs no look line and parks' "orchestrate cloud: with one model it logs no look line and parks"
like "$pair" 'parked: look review needs both models [(]#<id>[)]' "orchestrate cloud: its handoff says it parked for a model"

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
like "$(sed -n '/api.presence/,/^## /p' <<<"$dogfood")" 'workflow walk-account' \
	"dogfood: the presence check reads the claude.ai account before a step there"
like "$(skill orchestrate | sed -n '/^## 6/,/^## 7/p')" 'run `workflow walk-account` and name the account it prints in both' \
	"orchestrate: a walk's question and brief name the account its Chromium holds"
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
# u1-skeleton: the ui skill sends its reader to the installed UI SDK docs and
# copies no component list, which would go stale with the next beta.
ui=$(cat "$WF_ROOT"/skills/ui/* | tr '\n' ' ' | tr -s ' ')
like "$ui" 'node_modules/@ui-sdk/<framework>/docs/llms.txt' "ui: names the installed docs index"
like "$ui" 'node_modules/@ui-sdk/core/skills/ui-sdk/SKILL.md' "ui: names the installed vendor skill"
for name in 'Segmented Control' 'Trigger Menu' 'Waterfall'; do
	unlike "$ui" "$name" "ui: copies no component list ($name)"
done
like "$ui" 'a Shopify app uses Polaris, a Shopify theme plain Tailwind' "ui: Shopify uses no UI SDK"
like "$ui" 'pins one exact `@ui-sdk` version' "ui: a project pins one exact version"
like "$ui" 'A bump is a task of its own' "ui: a bump is a task of its own"
# The designer judges and drafts; the caller stores and publishes. A designer
# that edits or commits would put the look in code nobody reviewed.
designer=$(tr '\n' ' ' < "$WF_ROOT/agents/designer.md" | tr -s ' ')
like "$designer" 'You change no code and make no commit' "designer: changes no code and makes no commit"
like "$designer" '^---.*skills: - ui ' "designer: loads the ui skill"
# The look review's shots come from the script the skill ships, so both
# designers read the same set.
if [ -f "$WF_ROOT/skills/ui/shots.js" ]; then shots=ships; else shots=missing; fi
is "$shots" ships "ui: ships its shot script"
like "$(skill ui | sed -n '/^## 3\./,$p')" 'playwright-cli -s=<session> run-code' "ui: names how to run the shot script"
# u1-skeleton's look review: web.css imported into layer(ui-sdk) nested under
# the dialog's runtime reset, and the confirm drew see-through.
like "$(skill ui | sed -n '/^\*\*Groundwork first/,/^$/p' | tr '\n' ' ')" '@import "@ui-sdk/core/web.css";' \
	"ui: web.css is imported as it is"
# u1-skeleton's guard brief named seven mem subcommands to refuse, and the
# review found four more passing: a guard's brief starts from every command.
like "$(skill orchestrate | sed -n '/^\*\*Delegate/,/^\*\*Stalls/p' | tr '\n' ' ' | tr -s ' ')" \
	'starts from every command of that family and names the exceptions' \
	"orchestrate: a guard's brief is an allowlist"
# u2-design-first: a UI project's grill ends with the pair's design page and
# board, after the spec, with no approval and no look taste asked of Saiful.
eight=$(skill grill | sed -n '/^## 8\./,$p' | tr '\n' ' ' | tr -s ' ')
like "$(skill grill | grep -n '^## ' | tail -2 | tr '\n' ' ')" '## 7\. Write the spec .*## 8\. ' \
	"grill: the design step comes after the spec step"
like "$eight" '`design` page' "grill: names the design page"
for section in Tokens Type Layout Patterns States Loading; do
	like "$eight" "\`$section\`" "grill: the design page has its $section section"
done
like "$eight" 'artifact: board' "grill: the board's link is saved"
like "$eight" 'No approval follows' "grill: no approval follows the design page"
like "$eight" 'no UI .* ends at §7' "grill: a project with no UI ends as today"
like "$eight" 'no `@ui-sdk`' "grill: a Shopify board uses no UI SDK"
like "$(skill grill | sed -n '/^## 3\./,/^## 4\./p' | tr '\n' ' ')" 'look .* never his question' \
	"grill: the look is never asked of Saiful"
# The plan skill gives a UI milestone its screens, design sections and
# artifacts, and the look no acceptance line.
four=$(skill plan | sed -n '/^## 4\./,/^## 5\./p' | tr '\n' ' ' | tr -s ' ')
like "$four" 'Screens: Orders list \(loaded, empty\), New order' "plan: the plan shape has a Screens line"
like "$four" 'Design: design#layout' "plan: the plan shape has a Design line"
like "$four" 'The look gets no acceptance line' "plan: the look has no acceptance line"
like "$four" 'no `design` page, the design pair writes it' "plan: a missing design page is written first"
like "$four" 'in the same sitting' "plan: each screen's artifact is made in the same sitting"
like "$four" 'An artifact Saiful made .* starting point.* the plan links his' \
	"plan: Saiful's artifact is the starting point and the plan links it"
like "$four" 'no `@ui-sdk`' "plan: a Shopify screen's artifact uses no UI SDK"
like "$four" 'missing a screen.s artifact link is not stored' "plan: a plan missing a link is not stored"
# The tdd skill reads the installed UI SDK docs and checks colour and layout
# in a real browser; the reviewer reports four UI SDK slips and ignores style.
tdd=$(skill tdd | tr '\n' ' ' | tr -s ' ')
like "$tdd" 'node_modules/@ui-sdk' "tdd: the installed docs are UI SDK's current docs"
like "$tdd" 'Colour and layout .* real browser, never in jsdom' "tdd: colour and layout go to a real browser"
like "$reviewer" 'a hand-rolled `role=`' "reviewer: reports a hand-rolled role"
like "$reviewer" 'a bare `<button>`, `<input>`, `<select>` or `<textarea>`' "reviewer: reports a bare control"
like "$reviewer" 'a control with no name' "reviewer: reports a control with no name"
like "$reviewer" 'a destructive control with no `data-agent-confirm`' "reviewer: reports an unconfirmed destructive control"
like "$reviewer" 'Ignore style' "reviewer: still ignores style"
# A link pairs with its screen by its text, so the board's link or a second
# link for one screen never stands in for another screen's.
like "$four" "each link's text starting with the screen's name" "plan: a screen's link is named after it"
like "$(skill orchestrate | sed -n '/^## 0\./,/^## 1\./p' | tr '\n' ' ')" 'the build follows it' \
	"orchestrate: the build follows a screen's artifact"
# The u2 walk found no word on how Saiful's own artifact is linked: it goes
# after the pair's, its text also starting with the screen's name.
like "$four" "\[Orders list\]\(<url>\), \[Orders list, Saiful's\]\(<his url>\)" \
	"plan: Saiful's link follows the pair's, named after the screen"
# u3-look-gate: the look review is a step of every UI milestone, after the
# walk, on the code the walk saw; the pair judges it, never Saiful.
six=$(skill orchestrate | sed -n '/^## 6\./,/^## 7\./p' | tr '\n' ' ' | tr -s ' ')
like "$six" 'look review.* once the walk passed' "orchestrate: the look review runs after the walk"
like "$six" 'mem log "look reviewed <milestone> at <sha>"' "orchestrate: a look review ends with its look line"
like "$six" 'say what the two run on' "orchestrate: it says what the pair runs on before starting it"
like "$six" 'either model does not start.* park' "orchestrate: it parks when both models cannot start"
like "$six" 'still open after two fix rounds is diagnosed.* then parks' \
	"orchestrate: a look finding open after two fix rounds is diagnosed, then parks"
like "$six" "walker's taste notes go to the design pair" "orchestrate: a walk's taste goes to the pair"
like "$(skill orchestrate | sed -n '/^These are pushing/,/^$/p' | tr '\n' ' ')" 'The look is never his' \
	"orchestrate: the look is no taste call asked of Saiful"
unlike "$six" 'taste call goes to Saiful' "orchestrate: no walk taste goes to Saiful"
like "$(skill orchestrate | sed -n '/^## 1\./,/^## 2\./p' | tr '\n' ' ')" "UI milestone's first task is groundwork" \
	"orchestrate: a UI milestone starts with its groundwork task"
like "$(skill orchestrate | sed -n '/^\*\*Delegate/,/^\*\*Stalls/p' | tr '\n' ' ')" 'builds a screen names the ui skill' \
	"orchestrate: a screen's brief names the ui skill"
dogsix=$(skill dogfood | sed -n '/^## 6\./,$p' | tr '\n' ' ' | tr -s ' ')
like "$dogsix" 'taste.* for the design pair' "dogfood: its taste notes go to the pair"
unlike "$dogsix" 'for Saiful to judge' "dogfood: no taste goes to Saiful"
unlike "$(tr '\n' ' ' < "$WF_ROOT/agents/dogfooder.md")" 'taste notes for Saiful' "dogfooder: no taste notes for Saiful"
# u3-look-gate: one capture makes the whole set, a state a click opens and a
# move between two screens included, and says whether the move kept the
# header; a page visit that redraws everything is what reads as reloading.
uithree=$(skill ui | sed -n '/^## 3\./,$p' | tr '\n' ' ' | tr -s ' ')
like "$uithree" '"states": \[\{"screen", "state", "path", "click"\?\}\]' "ui: a shot set's job lists each state, a click opening one"
like "$uithree" 'move-<name>-<width>-100ms.png' "ui: the move is shot 100 ms after its click"
like "$uithree" '`kept`' "ui: the move says whether the header was kept"
like "$uithree" 'metrics.json' "ui: the measurements are kept as metrics.json"
like "$(skill ui | tr '\n' ' ')" 'A designer may ask the caller for one more shot' "ui: a designer may ask for one more shot"

# u4-web-components: a web-components page painted unstyled, then shifted, as
# the docs write it; written as its parts stand after upgrade, with each
# tag's display, it paints as it stays (research-ui-sdk#first-paint-measured).
wc=$(skill ui | sed -n '/^\*\*A web-components page paints as it stays/,/^$/p' | tr '\n' ' ' | tr -s ' ')
like "$wc" 'as it stands once its script has run' "ui: served web-components markup is written as upgraded"
like "$wc" 'the display its script injects' "ui: the page's stylesheet gives each tag its display"
like "$wc" 'ui-select-value' "ui: a select's value text is cleared before the parts are defined"
like "$wc" 'title is written when it opens' "ui: an alert dialog's title is written as it opens"
like "$wc" 'held back 2 seconds' "ui: checked with the script held back 2 seconds"
# The server never sees the hash: u4's held-back check covered only plain
# paths, and /orders#page-3 painted page 1 before page 3 (#3P6XM6FG).
like "$wc" 'every state its address can name, a hash state included' "ui: the held-back check covers hash states"
like "$wc" 'a script in the head marks such a load before the first paint' "ui: a hash state is marked before the first paint"
